// The requester's tickets in the portal (docs/domain-rules.md, "Portal"): the list, filtered by
// state, and beside it, or under it in a narrower window, the ticket the address opens, with its
// conversation, under which the requester writes a message (.portal-desk in portal.css). The core
// gives the portal only what the requester may read: no notes, nor where the help desk's replies
// went.
import {
  useCallback, useEffect, useId, useLayoutEffect, useRef, useState, useSyncExternalStore,
  type FormEvent, type ReactNode, type RefObject,
} from 'react'
import {
  getPortalTicket,
  listPortalTickets,
  Refused,
  Unauthorized,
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
import { scrollToShow } from '../sections'
import { useToast } from '../toastContext'
import { useLoad, type Loaded } from '../useAction'
import { usePoll } from '../usePoll'
import { portalWaitingWords, type WaitsFor } from '../waitingWords'
import { portalHomeHref, portalNewTicketHref, portalTicketHref, ticketInAddress, ticketNumber } from './route'
import type { Writings } from './writings'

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

/** A ticket's topic, by its path in the portal's language. */
function PortalTopicPath({ path }: { path: Record<string, string> }) {
  const { locale } = useI18n()
  return inLocale(path, locale)
}

/** A ticket's state; a waiting one says what it waits for, which tells the requester whose turn it is. */
function PortalState({ ticket }: { ticket: WaitsFor & { state: TicketState } }) {
  return <TicketStateMark state={ticket.state} words={portalWaitingWords(ticket, useI18n())} />
}

/** Whose a ticket in the list is: the requester's own, a colleague's in a key requester's list, or nobody's. */
function Whose({ requester }: { requester: PortalTicketRequester }) {
  const { t } = useI18n()
  return (
    <span>
      {requester.kind === 'you' ? t('portal.tickets.yours')
        : requester.kind === 'none' ? t('portal.tickets.noRequester')
          : t('portal.tickets.requester', { name: requester.name ?? t('portal.tickets.unnamed') })}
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

/** The window is too narrow for the list and the ticket side by side (portal.css). */
const stacked = () => window.matchMedia('(width < 1100px)').matches

/** The room kept around the open ticket's card when the list scrolls to show it, in px. */
const roomAround = 12

/**
 * The requester's tickets and the one the address opens, `ticket` as the address writes it; null
 * for none, when a wide window says beside the list that one can be chosen.
 *
 * Whether the list is a key requester's, as the core last said it (`ofCustomer`: their customer's
 * name, null for another requester, undefined before the first answer), is kept by the caller, so
 * that the headings do not change while another filter loads. So is what is written on the tickets
 * and not sent (`writings`), since another ticket is one press away.
 */
export function Tickets({ name, ticket, filter, onFilter, ofCustomer, onOfCustomer, writings, onSignedOut }: {
  /** The requester's, for the greeting. */
  name: string
  ticket: string | null
  filter: ListFilter
  onFilter: (filter: ListFilter) => void
  ofCustomer: OfCustomer
  onOfCustomer: (customer: string | null) => void
  writings: Writings
  onSignedOut: () => void
}) {
  const { t } = useI18n()
  const load = useCallback((ownRefresh: boolean) => listPortalTickets(filterStates[filter], ownRefresh), [filter])
  const list = useLoad(load, onSignedOut)
  // In a narrower window the list is above the ticket, and a card that comes or goes would move the
  // field under who is writing in it: the list waits until they are out of it.
  usePoll((ownRefresh) => {
    if (!(stacked() && document.activeElement instanceof HTMLTextAreaElement)) void list.reload(ownRefresh)
  })
  // The list as filtered now, for a message whose answer comes after another filter was picked.
  const reload = useRef(list.reload)
  useLayoutEffect(() => { reload.current = list.reload })
  const readAgain = useCallback(() => void reload.current(), [])
  // Read on every answer: becoming a key requester, or stopping, shows at the next one. A first
  // list that cannot be read names neither, so that the open ticket has its words all the same.
  const answered = list.data ? list.data.customer ?? null
    : list.error !== null && ofCustomer === undefined ? null : undefined
  useEffect(() => {
    if (answered !== undefined && answered !== ofCustomer) onOfCustomer(answered)
  }, [answered, ofCustomer, onOfCustomer])

  const column = useRef<HTMLDivElement>(null)
  const heading = useRef<HTMLHeadingElement>(null)
  const cardOf = (number: string) =>
    column.current?.querySelector<HTMLElement>(`a[href="${portalTicketHref(Number(number))}"]`)
  // Closing a ticket takes away the way back that was pressed: the keyboard, and a phone's screen,
  // go to the ticket's card, or to the list's heading when the list does not show it.
  const lastOpen = useRef(ticket)
  useEffect(() => {
    const left = lastOpen.current
    lastOpen.current = ticket
    if (ticket !== null || left === null) return
    const card = cardOf(left)
    if (card) card.focus()
    else {
      heading.current?.focus({ preventScroll: true })
      window.scrollTo(0, 0)
    }
  }, [ticket])
  // Beside the ticket the list scrolls by itself: a ticket opened by a link has its card brought
  // into view in it, once, as soon as the list is there. Only the list moves, never the page.
  const listSettled = list.data !== null || list.error !== null
  const shown = useRef<string | null>(null)
  useEffect(() => {
    if (!listSettled || shown.current === ticket) return
    shown.current = ticket
    const box = column.current
    const card = ticket === null ? null : cardOf(ticket)
    if (!box || !card || stacked()) return
    const place = card.getBoundingClientRect()
    box.scrollTop = scrollToShow(
      { scrolled: box.scrollTop, shown: box.clientHeight },
      { start: place.top - box.getBoundingClientRect().top + box.scrollTop, size: place.height },
      roomAround,
    )
  }, [ticket, listSettled])

  return (
    <div className="portal-desk">
      <div className="portal-list" ref={column}>
        <div className="portal-head">
          <h1>{t('portal.greeting', { name })}</h1>
          <button type="button" className="new-ticket" onClick={() => go(portalNewTicketHref)}>
            {t('portal.tickets.new')}
          </button>
        </div>
        <TicketList list={list} heading={heading} open={ticket === null ? null : ticketNumber(ticket)} filter={filter}
          onFilter={onFilter} ofCustomer={answered === undefined ? ofCustomer : answered} />
      </div>
      {ticket !== null ? (
        <TicketPage key={ticket} numberInAddress={ticket} ofCustomer={ofCustomer}
          listSettled={listSettled} writings={writings} onWritten={readAgain} onSignedOut={onSignedOut} />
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
function TicketList({ list, heading, open, filter, onFilter, ofCustomer }: {
  list: Loaded<PortalTicketList>
  /** The list's heading, where the keyboard goes when the ticket closed has no card in it. */
  heading: RefObject<HTMLHeadingElement | null>
  /** The number of the open ticket, if any. */
  open: number | null
  filter: ListFilter
  onFilter: (filter: ListFilter) => void
  ofCustomer: OfCustomer
}) {
  const { t, rich, errorText } = useI18n()
  const id = useId()
  const tickets = list.data?.tickets ?? null
  return (
    <section className="portal-tickets" aria-labelledby={id}>
      <div className="portal-list-head">
        <h2 id={id} ref={heading} tabIndex={-1}>
          {ofCustomer ? t('portal.tickets.ofCustomer', { customer: ofCustomer }) : t('portal.tickets')}
        </h2>
        <Segmented<ListFilter> label={t('portal.filter.label')} value={filter} onChange={onFilter}
          segments={(Object.keys(filterLabels) as ListFilter[]).map((value) => ({ value, label: t(filterLabels[value]) }))} />
      </div>
      {list.error !== null && <p className="error" role="alert">{errorText(list.error)}</p>}
      {tickets !== null && tickets.length === 0 && (
        <p className="empty">
          {filter === 'all' && t('portal.tickets.none', { action: t('portal.tickets.new') })}
          {filter === 'notClosed' && t('portal.tickets.noneOpen', { action: t('portal.tickets.new'), all: t('portal.filter.all') })}
          {filter === 'closed' && t('portal.tickets.noneHere', { all: t('portal.filter.all') })}
        </p>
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
                  <PortalState ticket={ticket} />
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

/**
 * The open ticket's card, whatever is known of the ticket: the way back, which a wide window has no
 * need of, then the card with `heading`, the same element from the first moment to the last.
 *
 * Opening a ticket shows it from its top, with the keyboard on its heading, so that a screen reader
 * says it and the Tab key goes on into it. In a narrower window its top is under the list: the page
 * comes to it, and again as the list above it, the way back and the ticket arrive and move it
 * (`listSettled`, `ticketSettled`), as with a link from an e-mail, unless the requester has gone
 * elsewhere meanwhile.
 */
function OpenTicket({ heading, title: given, listSettled, ticketSettled, ofCustomer, children }: {
  heading: ReactNode
  /** Where the heading is, for who brings the keyboard to it later. */
  title?: RefObject<HTMLSpanElement | null>
  /** The list has answered, or failed to. */
  listSettled: boolean
  /** So has the ticket, or there is none to read. */
  ticketSettled: boolean
  ofCustomer: OfCustomer
  children?: ReactNode
}) {
  const box = useRef<HTMLDivElement>(null)
  const own = useRef<HTMLSpanElement>(null)
  const title = given ?? own
  const opened = useRef(false)
  const wayBack = ofCustomer !== undefined
  useEffect(() => {
    const first = !opened.current
    opened.current = true
    if (!first && document.activeElement !== title.current) return
    title.current?.focus({ preventScroll: true })
    if (stacked()) box.current?.scrollIntoView()
    else if (first) window.scrollTo(0, 0)
  }, [listSettled, ticketSettled, wayBack, title])
  return (
    <div className="portal-open" ref={box}>
      <BackToList ofCustomer={ofCustomer} />
      <Card title={<span ref={title} tabIndex={-1}>{heading}</span>}>{children}</Card>
    </div>
  )
}

interface OpenProps {
  /** The number of the ticket as the address writes it. */
  numberInAddress: string
  ofCustomer: OfCustomer
  /** The list has answered, or failed to. */
  listSettled: boolean
  writings: Writings
  /** A message was sent: the list has it to show too. */
  onWritten: () => void
  onSignedOut: () => void
}

/**
 * The ticket the address opens: one numbered too long to be any ticket's is not among the
 * requester's, as the core answers for one it does not show. It speaks of the requester's tickets
 * as the list does, of their customer's for a key requester (`ofCustomer`, as the list last said it;
 * undefined until it is known, when the page names neither).
 */
function TicketPage(props: OpenProps) {
  const { t } = useI18n()
  const { numberInAddress, listSettled, ofCustomer } = props
  const number = ticketNumber(numberInAddress)
  if (number !== null) return <Ticket number={number} {...props} />
  return (
    <OpenTicket heading={t('portal.ticket.heading', { number: numberInAddress })} listSettled={listSettled}
      ticketSettled ofCustomer={ofCustomer}>
      <NotAmong numberInAddress={numberInAddress} ofCustomer={ofCustomer} />
    </OpenTicket>
  )
}

/**
 * Says that a ticket is not among the requester's, whether it exists or not; for a key requester,
 * not among their customer's.
 */
function NotAmong({ numberInAddress, ofCustomer }: Pick<OpenProps, 'numberInAddress' | 'ofCustomer'>) {
  const { t } = useI18n()
  if (ofCustomer === undefined) return null
  return (
    <p className="empty" role="alert">
      {ofCustomer
        ? t('portal.ticket.notFoundOfCustomer', { number: numberInAddress, customer: ofCustomer })
        : t('portal.ticket.notFound', { number: numberInAddress })}
    </p>
  )
}

/**
 * A ticket the requester sees: what it is, where it stands, and its conversation. While it loads,
 * or when it cannot be read, its heading names it by its number alone.
 */
function Ticket({ number, numberInAddress, ofCustomer, listSettled, writings, onWritten, onSignedOut }: OpenProps & {
  number: number
}) {
  const { t, formatTime, errorText } = useI18n()
  const conversation = useId()
  const load = useCallback((ownRefresh: boolean) => getPortalTicket(number, ownRefresh), [number])
  const { data, error, reload } = useLoad(load, onSignedOut)
  usePoll(reload)
  // Not found also once shown: the ticket became a parent, say, and the requester sees it no more.
  const notFound = error instanceof Refused && error.status === 404
  const ticket = notFound ? null : data
  // What was typed when it did goes with its form, and the keyboard with it: to the heading, then,
  // without moving the page. Whoever is elsewhere stays there.
  const heading = useRef<HTMLSpanElement>(null)
  useEffect(() => {
    if (notFound && document.activeElement === document.body) heading.current?.focus({ preventScroll: true })
  }, [notFound])
  // A message sent from here has its answer here, also when the form that sent it has gone and come
  // back meanwhile: the conversation has it to show.
  const sending = useSyncExternalStore(writings.subscribe, () => writings.on(number).sending)
  const wasSending = useRef(sending)
  useEffect(() => {
    if (wasSending.current && !sending) void reload()
    wasSending.current = sending
  }, [sending, reload])
  const called = ticket === null
    ? t('portal.ticket.heading', { number: numberInAddress })
    : <><span className="number">#{ticket.number}</span> {ticket.title}</>
  return (
    <OpenTicket heading={called} title={heading} listSettled={listSettled} ticketSettled={data !== null || error !== null}
      ofCustomer={ofCustomer}>
      {notFound ? (
        <>
          <NotAmong numberInAddress={numberInAddress} ofCustomer={ofCustomer} />
          <NotSent number={number} writings={writings} />
        </>
      ) : error !== null && <p className="error" role="alert">{errorText(error)}</p>}
      {ticket !== null && (
        <>
          <dl className="label-values">
            <div>
              <dt>{t('portal.ticket.state')}</dt>
              <dd><PortalState ticket={ticket} /></dd>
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
              ? <p className="empty">
                {t(ticket.state === 'closed' ? 'portal.ticket.noMessages' : 'portal.ticket.noMessagesWrite')}
              </p>
              : <ol>{ticket.conversation.map((message) => <Message key={message.id} message={message} />)}</ol>}
          </section>
          <WriteMessage number={ticket.number} closed={ticket.state === 'closed'} ofCustomer={ofCustomer} writings={writings}
            onWritten={onWritten} onSignedOut={onSignedOut} />
        </>
      )}
    </OpenTicket>
  )
}

/**
 * What the requester wrote on a ticket that is no longer among theirs, to be copied from: it was not
 * sent, and cannot be. Nothing when they wrote nothing, or while its sending has no answer.
 */
function NotSent({ number, writings }: { number: number; writings: Writings }) {
  const { t } = useI18n()
  const id = useId()
  const { body, sending } = useSyncExternalStore(writings.subscribe, () => writings.on(number))
  if (sending || body.trim() === '') return null
  return (
    <div className="portal-write">
      <p className="warning" role="alert" id={id}>{t('portal.write.notSentKept')}</p>
      <textarea rows={5} readOnly value={body} aria-labelledby={id} />
    </div>
  )
}

/** Whether the address opens the ticket with this number, wherever the requester was before. */
function isOpen(number: number): boolean {
  const open = ticketInAddress(window.location.hash)
  return open !== null && ticketNumber(open) === number
}

/**
 * The form under the conversation where the requester writes a message on the ticket, which counts
 * as one received by e-mail: on a closed ticket it opens a new ticket, which the portal then shows,
 * unless the requester has gone to another one meanwhile. What is being written stays while the
 * ticket is read again on its timer, and is found again on coming back from another ticket
 * (`writings`), also while it is being sent, when it cannot change, and with the reason when it was
 * refused. A message refused while its ticket is not the open one is said in a toast.
 */
function WriteMessage({ number, closed, ofCustomer, writings, onWritten, onSignedOut }: {
  number: number
  closed: boolean
  ofCustomer: OfCustomer
  writings: Writings
  onWritten: () => void
  onSignedOut: () => void
}) {
  const { t, errorText } = useI18n()
  const id = useId()
  const showToast = useToast()
  const { body, sending, error } = useSyncExternalStore(writings.subscribe, () => writings.on(number))
  // The browser asks for an empty message; one of spaces only, it does not.
  const [tried, setTried] = useState(false)
  const empty = body.trim() === ''

  async function submit(event: FormEvent) {
    event.preventDefault()
    setTried(true)
    if (empty) return
    try {
      const landed = await writings.send(number, (text) => writePortalMessage(number, text.trim()))
      setTried(false)
      onWritten()
      if (landed !== number && isOpen(number)) go(portalTicketHref(landed))
    } catch (refused) {
      if (refused instanceof Unauthorized) onSignedOut()
      else if (!isOpen(number)) {
        const gone = refused instanceof Refused && refused.status === 404
        showToast({
          message: gone ? t('portal.write.notSentGone', { number }) : t('portal.write.notSent', { number }),
          action: { label: gone ? t('portal.write.showText') : t('portal.write.openTicket'), run: () => go(portalTicketHref(number)) },
        })
      }
    }
  }

  const refusal = tried && empty ? t('portal.write.empty')
    : error === null ? null
      : error instanceof Refused && error.status === 404
        ? (ofCustomer ? t('portal.write.goneOfCustomer', { customer: ofCustomer }) : t('portal.write.gone'))
        : errorText(error)

  return (
    <section className="portal-write" aria-labelledby={`${id}-heading`}>
      <h3 id={`${id}-heading`}>{t('portal.write.heading')}</h3>
      <form className="stacked" onSubmit={(e) => void submit(e)}>
        <p className={closed ? 'warning' : 'hint'}>{closed ? t('portal.write.closed') : t('portal.write.intro')}</p>
        <label>
          {t('portal.write.message')}
          <textarea required rows={5} value={body} readOnly={sending}
            onChange={(e) => writings.write(number, e.target.value)} />
        </label>
        {refusal !== null && <p className="error" role="alert">{refusal}</p>}
        <div className="portal-write-foot">
          <button type="submit" className="primary" disabled={sending}>{t('portal.write.submit')}</button>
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
