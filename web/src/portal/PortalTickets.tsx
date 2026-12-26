// The requester's tickets in the portal (docs/domain-rules.md, "Portal"): the list, filtered by
// state, and beside it, or under it in a narrower window, the ticket the address opens, with its
// conversation, under which the requester writes a message (.portal-desk in portal.css). The core
// gives the portal only what the requester may read: no notes, nor where the help desk's replies
// went.
import { useCallback, useEffect, useId, useRef, useState, type FormEvent, type ReactNode } from 'react'
import {
  getPortalTicket,
  listPortalTickets,
  Refused,
  writePortalMessage,
  type PortalMessage,
  type PortalTicketList,
  type PortalTicketRequester,
  type TicketState,
} from '../api/client'
import { Card } from '../Card'
import { useI18n } from '../i18n/context'
import { inLocale } from '../i18n/locale'
import { ShortInstant } from '../Instant'
import { Segmented } from '../Segmented'
import { TicketStateMark } from '../StateMark'
import { Tag } from '../Tag'
import { allStates, go, notClosed } from '../route'
import { useAction, useLoad, type Loaded } from '../useAction'
import { usePoll } from '../usePoll'
import { portalHomeHref, portalNewTicketHref, portalTicketHref, ticketInAddress, ticketNumber } from './route'

/** Which tickets the list shows, by state, as the requester picks them. */
export type ListFilter = 'notClosed' | 'closed' | 'all'

const filterStates: Record<ListFilter, TicketState[]> = {
  notClosed,
  closed: ['closed'],
  all: allStates,
}

const filterLabels = {
  notClosed: 'portal.filter.notClosed',
  closed: 'portal.filter.closed',
  all: 'portal.filter.all',
} as const

/** What the requester wrote on each ticket, by its number, and has not sent. */
export type Unsent = Map<number, string>

/** A ticket's topic, by its path in the portal's language. */
function PortalTopicPath({ path }: { path: Record<string, string> }) {
  const { locale } = useI18n()
  return inLocale(path, locale)
}

/** Whose a ticket in the list is: the requester's own, a colleague's in a key requester's list, or nobody's. */
function Whose({ requester }: { requester: PortalTicketRequester }) {
  const { t } = useI18n()
  if (requester.kind === 'none') return <span>{t('portal.tickets.noRequester')}</span>
  return (
    <span>
      {t('portal.tickets.requester')}:{' '}
      {requester.kind === 'you' ? t('portal.tickets.you') : requester.name ?? t('portal.tickets.unnamed')}
    </span>
  )
}

/**
 * Whose tickets the requester's list holds, as the core last said it: a key requester's customer, by
 * name; null for the requester's own; undefined while it is not known yet.
 */
export type OfCustomer = string | null | undefined

/**
 * The way back to the list, from a ticket or the form of a new one, named as the list is: a key
 * requester's by their customer (`ofCustomer`); nothing while it is not known yet.
 */
export function BackToList({ ofCustomer }: { ofCustomer: OfCustomer }) {
  const { t } = useI18n()
  if (ofCustomer === undefined) return null
  return (
    <a className="back" href={portalHomeHref}>
      {ofCustomer ? t('portal.ticket.backToCustomer', { customer: ofCustomer }) : t('portal.ticket.back')}
    </a>
  )
}

/**
 * The requester's tickets and the one the address opens, `ticket` as the address writes it; null
 * for none, when a wide window says beside the list that one can be chosen.
 *
 * Whether the list is a key requester's, as the core last said it (`ofCustomer`: their customer's
 * name, null for another requester, undefined before the first answer), is kept by the caller, so
 * that the headings do not change while another filter loads. So is what is written on a ticket and
 * not sent (`unsent`), since another ticket is one press away.
 */
export function Tickets({ name, ticket, filter, onFilter, ofCustomer, onOfCustomer, unsent, onSignedOut }: {
  /** The requester's, for the greeting. */
  name: string
  ticket: string | null
  filter: ListFilter
  onFilter: (filter: ListFilter) => void
  ofCustomer: OfCustomer
  onOfCustomer: (customer: string | null) => void
  unsent: Unsent
  onSignedOut: () => void
}) {
  const { t } = useI18n()
  const load = useCallback((ownRefresh: boolean) => listPortalTickets(filterStates[filter], ownRefresh), [filter])
  const list = useLoad(load, onSignedOut)
  usePoll(list.reload)
  // Read on every answer: becoming a key requester, or stopping, shows at the next one. A first
  // list that cannot be read names neither, so that the open ticket has its words all the same.
  const answered = list.data ? list.data.customer ?? null
    : list.error !== null && ofCustomer === undefined ? null : undefined
  useEffect(() => {
    if (answered !== undefined && answered !== ofCustomer) onOfCustomer(answered)
  }, [answered, ofCustomer, onOfCustomer])

  const column = useRef<HTMLDivElement>(null)
  // Closing a ticket takes away the way back that was pressed: the keyboard, and a phone's screen,
  // go to the ticket's card, or to the list's top when the list does not show it.
  const lastOpen = useRef(ticket)
  useEffect(() => {
    const left = lastOpen.current
    lastOpen.current = ticket
    if (ticket !== null || left === null) return
    const card = column.current?.querySelector<HTMLElement>(`a[href="${portalTicketHref(Number(left))}"]`)
    if (card) card.focus()
    else {
      column.current?.focus({ preventScroll: true })
      window.scrollTo(0, 0)
    }
  }, [ticket])

  return (
    <div className="portal-desk">
      <div className="portal-list" ref={column} tabIndex={-1}>
        <div className="portal-head">
          <h1>{t('portal.greeting', { name })}</h1>
          <button type="button" className="new-ticket" onClick={() => go(portalNewTicketHref)}>
            {t('portal.tickets.new')}
          </button>
        </div>
        <TicketList list={list} open={ticket === null ? null : ticketNumber(ticket)} filter={filter}
          onFilter={onFilter} ofCustomer={answered === undefined ? ofCustomer : answered} />
      </div>
      {ticket !== null ? (
        <TicketPage key={ticket} numberInAddress={ticket} ofCustomer={ofCustomer}
          listSettled={list.data !== null || list.error !== null} unsent={unsent}
          onWritten={list.reload} onSignedOut={onSignedOut} />
      ) : list.data !== null && list.data.tickets.length > 0 && (
        <Card className="portal-none-open"><p className="empty">{t('portal.ticket.choose')}</p></Card>
      )}
    </div>
  )
}

/**
 * The tickets the requester sees, in the states picked, the last changed first, a card each. A key
 * requester's list holds every ticket of their customer: its heading names the customer. A card is
 * one link to its ticket, but for its last change, in short: the button that shows its exact time
 * stands beside the link, not in it.
 */
function TicketList({ list, open, filter, onFilter, ofCustomer }: {
  list: Loaded<PortalTicketList>
  /** The number of the open ticket, if any. */
  open: number | null
  filter: ListFilter
  onFilter: (filter: ListFilter) => void
  ofCustomer: OfCustomer
}) {
  const { t, rich, errorText } = useI18n()
  const heading = useId()
  const tickets = list.data?.tickets ?? null
  return (
    <section className="portal-tickets" aria-labelledby={heading}>
      <div className="portal-list-head">
        <h2 id={heading}>
          {ofCustomer ? t('portal.tickets.ofCustomer', { customer: ofCustomer }) : t('portal.tickets')}
        </h2>
        <Segmented<ListFilter> label={t('portal.filter.label')} value={filter} onChange={onFilter}
          segments={(Object.keys(filterLabels) as ListFilter[]).map((value) => ({ value, label: t(filterLabels[value]) }))} />
      </div>
      {list.error !== null && <p className="error" role="alert">{errorText(list.error)}</p>}
      {tickets !== null && tickets.length === 0 && (
        <p className="empty">{filter === 'all' ? t('portal.tickets.none') : t('portal.tickets.noneHere')}</p>
      )}
      {tickets !== null && tickets.length > 0 && (
        <ul>
          {tickets.map((ticket) => (
            <li key={ticket.number}>
              <Card className={ticket.state === 'closed' ? 'portal-ticket closed' : 'portal-ticket'}>
                <a href={portalTicketHref(ticket.number)} aria-current={ticket.number === open ? 'true' : undefined}>
                  <span className="title">#{ticket.number} {ticket.title}</span>
                  <span className="about">
                    {ticket.topic && (
                      <span>
                        <span className="visually-hidden">{t('portal.ticket.topic')}: </span>
                        <PortalTopicPath path={ticket.topic} />
                      </span>
                    )}
                    <Whose requester={ticket.requester} />
                  </span>
                  <TicketStateMark state={ticket.state} />
                </a>
                <p className="changed">
                  {rich('portal.ticket.changed', { time: <ShortInstant at={ticket.updated_at} /> })}
                </p>
              </Card>
            </li>
          ))}
        </ul>
      )}
    </section>
  )
}

/** The window is too narrow for the list and the ticket side by side (portal.css). */
const stacked = '(width < 1100px)'

/**
 * The open ticket's card, whatever is known of the ticket: the way back, which a wide window has no
 * need of, then the card with `heading`, the same element from the first moment to the last.
 *
 * Opening a ticket shows it from its top, with the keyboard on its heading, so that a screen reader
 * says it and the Tab key goes on into it. In a narrower window its top is under the list: the page
 * comes to it, and again as the list above it, the way back and the ticket arrive and move it
 * (`settled`), as with a link from an e-mail, unless the requester has gone elsewhere meanwhile.
 */
function OpenTicket({ heading, settled, ofCustomer, children }: {
  heading: ReactNode
  /** Changes as what decides where the ticket stands on the page arrives. */
  settled: string
  ofCustomer: OfCustomer
  children?: ReactNode
}) {
  const box = useRef<HTMLDivElement>(null)
  const title = useRef<HTMLSpanElement>(null)
  const opened = useRef(false)
  const wayBack = ofCustomer !== undefined
  useEffect(() => {
    const first = !opened.current
    opened.current = true
    if (!first && document.activeElement !== title.current) return
    title.current?.focus({ preventScroll: true })
    if (window.matchMedia(stacked).matches) box.current?.scrollIntoView()
    else if (first) window.scrollTo(0, 0)
  }, [settled, wayBack])
  return (
    <div className="portal-open" ref={box}>
      <BackToList ofCustomer={ofCustomer} />
      <Card title={<span ref={title} tabIndex={-1}>{heading}</span>}>{children}</Card>
    </div>
  )
}

/**
 * The ticket the address opens, numbered `numberInAddress` as the address writes it: one too long
 * to be any ticket's is not among the requester's, as the core answers for one it does not show.
 * It speaks of the requester's tickets as the list does, of their customer's for a key requester
 * (`ofCustomer`, as the list last said it; undefined until it is known, when the page names
 * neither).
 */
function TicketPage({ numberInAddress, listSettled, ...rest }: {
  numberInAddress: string
  ofCustomer: OfCustomer
  /** The list has answered, or failed to. */
  listSettled: boolean
  unsent: Unsent
  /** A message was sent: the list has it to show too. */
  onWritten: () => Promise<void>
  onSignedOut: () => void
}) {
  const number = ticketNumber(numberInAddress)
  return number === null
    ? <NotFound numberInAddress={numberInAddress} settled={String(listSettled)} ofCustomer={rest.ofCustomer} />
    : <Ticket number={number} numberInAddress={numberInAddress} listSettled={listSettled} {...rest} />
}

/**
 * A ticket that is not among the requester's, whether it exists or not; for a key requester, not
 * among their customer's.
 */
function NotFound({ numberInAddress, settled, ofCustomer }: {
  numberInAddress: string
  settled: string
  ofCustomer: OfCustomer
}) {
  const { t } = useI18n()
  return (
    <OpenTicket heading={t('portal.ticket.heading', { number: numberInAddress })} settled={settled} ofCustomer={ofCustomer}>
      {ofCustomer !== undefined && (
        <p className="empty" role="alert">
          {ofCustomer
            ? t('portal.ticket.notFoundOfCustomer', { number: numberInAddress, customer: ofCustomer })
            : t('portal.ticket.notFound', { number: numberInAddress })}
        </p>
      )}
    </OpenTicket>
  )
}

/**
 * A ticket the requester sees: what it is, where it stands, and its conversation. While it loads,
 * or when it cannot be read, its heading names it by its number alone.
 */
function Ticket({ number, numberInAddress, ofCustomer, listSettled, unsent, onWritten, onSignedOut }: {
  number: number
  numberInAddress: string
  ofCustomer: OfCustomer
  listSettled: boolean
  unsent: Unsent
  onWritten: () => Promise<void>
  onSignedOut: () => void
}) {
  const { t, formatTime, errorText } = useI18n()
  const conversation = useId()
  const load = useCallback((ownRefresh: boolean) => getPortalTicket(number, ownRefresh), [number])
  const { data: ticket, error, reload } = useLoad(load, onSignedOut)
  usePoll(reload)
  const settled = `${listSettled} ${ticket !== null || error !== null}`

  // Not found also once shown: the ticket became a parent, say, and the requester sees it no more.
  if (error instanceof Refused && error.status === 404) {
    return <NotFound numberInAddress={numberInAddress} settled={settled} ofCustomer={ofCustomer} />
  }
  const heading = ticket === null
    ? t('portal.ticket.heading', { number: numberInAddress })
    : <><span className="number">#{ticket.number}</span> {ticket.title}</>
  return (
    <OpenTicket heading={heading} settled={settled} ofCustomer={ofCustomer}>
      {error !== null && <p className="error" role="alert">{errorText(error)}</p>}
      {ticket !== null && (
        <>
          <dl className="label-values">
            <div>
              <dt>{t('portal.ticket.state')}</dt>
              <dd><TicketStateMark state={ticket.state} /></dd>
            </div>
            {ticket.topic && (
              <div>
                <dt>{t('portal.ticket.topic')}</dt>
                <dd><PortalTopicPath path={ticket.topic} /></dd>
              </div>
            )}
            <div>
              <dt>{t('portal.ticket.opened')}</dt>
              <dd><time dateTime={ticket.created_at}>{formatTime(ticket.created_at)}</time></dd>
            </div>
            <div>
              <dt>{t('portal.ticket.lastChange')}</dt>
              <dd><time dateTime={ticket.updated_at}>{formatTime(ticket.updated_at)}</time></dd>
            </div>
          </dl>
          <section className="portal-conversation" aria-labelledby={conversation}>
            <h3 id={conversation}>{t('portal.ticket.conversation')}</h3>
            {ticket.conversation.length === 0
              ? <p className="empty">{t('portal.ticket.noMessages')}</p>
              : <ol>{ticket.conversation.map((message) => <Message key={message.id} message={message} />)}</ol>}
          </section>
          <WriteMessage number={ticket.number} closed={ticket.state === 'closed'} ofCustomer={ofCustomer} unsent={unsent}
            onWritten={() => { void reload(); void onWritten() }} onSignedOut={onSignedOut} />
        </>
      )}
    </OpenTicket>
  )
}

/**
 * The form under the conversation where the requester writes a message on the ticket, which counts
 * as one received by e-mail: on a closed ticket it opens a new ticket, which the portal then shows,
 * unless the requester has gone to another one meanwhile. What is being written stays while the
 * ticket is read again on its timer, and is found again on coming back from another ticket
 * (`unsent`). It cannot change while it is being sent, so that clearing the field once it is sent
 * loses nothing, and leaves `unsent` for that time, so that it is not found, and sent, twice.
 */
function WriteMessage({ number, closed, ofCustomer, unsent, onWritten, onSignedOut }: {
  number: number
  closed: boolean
  ofCustomer: OfCustomer
  unsent: Unsent
  onWritten: () => void
  onSignedOut: () => void
}) {
  const { t, errorText } = useI18n()
  const id = useId()
  const action = useAction(onSignedOut)
  const [body, setBody] = useState(() => unsent.get(number) ?? '')
  // The browser asks for an empty message; one of spaces only, it does not.
  const [tried, setTried] = useState(false)
  const empty = body.trim() === ''

  function write(text: string) {
    setBody(text)
    unsent.set(number, text)
  }

  function submit(event: FormEvent) {
    event.preventDefault()
    setTried(true)
    if (empty) return
    let landed = number
    unsent.delete(number)
    void action.run(async () => {
      landed = await writePortalMessage(number, body.trim())
    }).then((ok) => {
      if (!ok) {
        // Something written on it since, on coming back, is not written over.
        if (!unsent.has(number)) unsent.set(number, body)
        return
      }
      setBody('')
      setTried(false)
      onWritten()
      const open = ticketInAddress(window.location.hash)
      if (landed !== number && open !== null && ticketNumber(open) === number) go(portalTicketHref(landed))
    })
  }

  const refusal = tried && empty ? t('portal.write.empty')
    : action.error === null ? null
      : action.error instanceof Refused && action.error.status === 404
        ? (ofCustomer ? t('portal.write.goneOfCustomer', { customer: ofCustomer }) : t('portal.write.gone'))
        : errorText(action.error)

  return (
    <section className="portal-write" aria-labelledby={`${id}-heading`}>
      <h3 id={`${id}-heading`}>{t('portal.write.heading')}</h3>
      <form className="stacked" onSubmit={submit}>
        <p className={closed ? 'warning' : 'hint'}>{closed ? t('portal.write.closed') : t('portal.write.intro')}</p>
        <label>
          {t('portal.write.message')}
          <textarea required rows={5} value={body} readOnly={action.busy} onChange={(e) => write(e.target.value)} />
        </label>
        {refusal !== null && <p className="error" role="alert">{refusal}</p>}
        <div className="portal-write-foot">
          <button type="submit" className="primary" disabled={action.busy}>{t('portal.write.submit')}</button>
        </div>
      </form>
    </section>
  )
}

/**
 * A message of the conversation: what the help desk received, or its reply, marked by an edge in the
 * accent. Each says in its tag which it is.
 */
function Message({ message }: { message: PortalMessage }) {
  const { t, formatTime } = useI18n()
  const reply = message.direction === 'outbound'
  const who = reply
    ? message.author ?? t('portal.message.helpDesk')
    : message.yours ? t('portal.message.you') : message.author ?? '—'
  return (
    <li className={reply ? 'portal-message reply' : 'portal-message'}>
      <div className="portal-message-head">
        <Tag tone={reply ? 'accent' : undefined}>
          {reply ? t('portal.message.reply')
            : message.automatic ? t('portal.message.automatic') : t('portal.message.message')}
        </Tag>
        <span className="author">{who}</span>
        <time dateTime={message.created_at}>{formatTime(message.created_at)}</time>
      </div>
      <p>{message.body}</p>
    </li>
  )
}
