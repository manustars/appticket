// The requester's tickets in the portal (docs/domain-rules.md, "Portal"): the list, filtered by
// state, and each ticket with its conversation, under which the requester writes a message. The
// core gives the portal only what the requester may read: no notes, nor where the help desk's
// replies went.
import { useCallback, useEffect, useId, useState, type FormEvent, type ReactNode } from 'react'
import {
  getPortalTicket,
  listPortalTickets,
  Refused,
  writePortalMessage,
  type PortalMessage,
  type PortalTicketRequester,
  type TicketState,
} from '../api/client'
import { useI18n } from '../i18n/context'
import { inLocale } from '../i18n/locale'
import { Pill, Pills } from '../Pills'
import { allStates, go, notClosed } from '../route'
import { useAction, useLoad } from '../useAction'
import { usePoll } from '../usePoll'
import { portalHomeHref, portalTicketHref, ticketNumber } from './route'

/** Which tickets the list shows, by state, as the requester picks them with its pills. */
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

/**
 * Whose a ticket in a key requester's list is: theirs, a colleague's, or nobody's. A colleague
 * too long for the column, as one known only by a long address, is cut short in a wide window
 * (portal.css), and is there in full on hover, to screen readers, and while the ticket's row has
 * the keyboard's focus.
 */
function Whose({ requester }: { requester: PortalTicketRequester }) {
  const { t } = useI18n()
  const who = requester.kind === 'you' ? t('portal.tickets.you')
    : requester.kind === 'none' ? t('portal.tickets.noRequester')
      : requester.name ?? t('portal.tickets.unnamed')
  return (
    <span className={`whose ${requester.kind}`} title={requester.kind === 'colleague' ? who : undefined}>
      <span className="visually-hidden">{t('portal.tickets.requester')}: </span>
      {who}
    </span>
  )
}

/**
 * The way back to the list, named as the list is: a key requester's by their customer
 * (`ofCustomer`); nothing while it is not known yet.
 */
function BackToList({ ofCustomer }: { ofCustomer: string | null | undefined }) {
  const { t } = useI18n()
  if (ofCustomer === undefined) return null
  return (
    <a className="back" href={portalHomeHref}>
      {ofCustomer ? t('portal.ticket.backToCustomer', { customer: ofCustomer }) : t('portal.ticket.back')}
    </a>
  )
}

/**
 * The tickets the requester sees, in the states picked, the last changed first. A key requester's
 * list holds every ticket of their customer: its heading names the customer, and each ticket says
 * whose it is. Whether the list is a key requester's, as the core last said it (`ofCustomer`:
 * their customer's name, null for another requester, undefined before the first answer), is kept
 * by the caller, so that the heading does not change while another filter or the list after a
 * ticket loads.
 */
export function TicketList({ filter, onFilter, ofCustomer, onOfCustomer, onSignedOut }: {
  filter: ListFilter
  onFilter: (filter: ListFilter) => void
  ofCustomer: string | null | undefined
  onOfCustomer: (customer: string | null) => void
  onSignedOut: () => void
}) {
  const { t, formatTime, errorText } = useI18n()
  const heading = useId()
  const load = useCallback((ownRefresh: boolean) => listPortalTickets(filterStates[filter], ownRefresh), [filter])
  const { data: list, error, reload } = useLoad(load, onSignedOut)
  usePoll(reload)
  // Read on every answer: becoming a key requester, or stopping, shows at the next one.
  const answered = list === null ? undefined : list.customer ?? null
  useEffect(() => {
    if (answered !== undefined && answered !== ofCustomer) onOfCustomer(answered)
  }, [answered, ofCustomer, onOfCustomer])
  const tickets = list?.tickets ?? null
  const shownCustomer = answered === undefined ? ofCustomer : answered

  return (
    <section className="panel portal-tickets" aria-labelledby={heading}>
      <h2 id={heading}>
        {shownCustomer ? t('portal.tickets.ofCustomer', { customer: shownCustomer }) : t('portal.tickets')}
      </h2>
      <Pills label={t('portal.filter.label')}>
        {(Object.keys(filterLabels) as ListFilter[]).map((choice) => (
          <Pill key={choice} pressed={filter === choice} onPress={() => onFilter(choice)}>
            {t(filterLabels[choice])}
          </Pill>
        ))}
      </Pills>
      {error !== null && <p className="error" role="alert">{errorText(error)}</p>}
      {tickets !== null && tickets.length === 0 && (
        <p className="empty">{filter === 'all' ? t('portal.tickets.none') : t('portal.tickets.noneHere')}</p>
      )}
      {tickets !== null && tickets.length > 0 && (
        <ul className={answered ? 'portal-ticket-list of-customer' : 'portal-ticket-list'}>
          {tickets.map((ticket) => (
            <li key={ticket.number} className={ticket.state}>
              <a href={portalTicketHref(ticket.number)}>
                <span className="number">#{ticket.number}</span>
                <span className="main">
                  <span className="title">{ticket.title}</span>
                  {ticket.topic && (
                    <span className="topic">
                      <span className="visually-hidden">{t('portal.ticket.topic')}: </span>
                      <PortalTopicPath path={ticket.topic} />
                    </span>
                  )}
                </span>
                {answered && <Whose requester={ticket.requester} />}
                <span className="meta">
                  <span className={`state ${ticket.state}`}>{t(`state.${ticket.state}`)}</span>
                  <time className="when" dateTime={ticket.updated_at}>
                    {t('portal.ticket.changed', { time: formatTime(ticket.updated_at) })}
                  </time>
                </span>
              </a>
            </li>
          ))}
        </ul>
      )}
    </section>
  )
}

/**
 * The ticket the address opens, numbered `numberInAddress` as the address writes it: one too long
 * to be any ticket's is not among the requester's, as the core answers for one it does not show.
 * Its way back names the list as the list does: whether it is a key requester's (`ofCustomer`, as
 * TicketList keeps it) is asked of the list once when the ticket opens before the list did, from a
 * link or on a reload; until then the page names neither.
 */
export function TicketPage({ numberInAddress, ofCustomer, onOfCustomer, onSignedOut }: {
  numberInAddress: string
  ofCustomer: string | null | undefined
  onOfCustomer: (customer: string | null) => void
  onSignedOut: () => void
}) {
  // A ticket opens at its top, wherever the list was scrolled to.
  useEffect(() => { window.scrollTo(0, 0) }, [numberInAddress])
  useEffect(() => {
    if (ofCustomer !== undefined) return
    let gone = false
    // A list that cannot be read names neither the list nor the ticket as a key requester's; the
    // ticket's own read says what went wrong.
    listPortalTickets(notClosed).then(
      (list) => { if (!gone) onOfCustomer(list.customer ?? null) },
      () => { if (!gone) onOfCustomer(null) })
    return () => { gone = true }
  }, [ofCustomer, onOfCustomer])
  const number = ticketNumber(numberInAddress)
  return number === null
    ? <NotFound numberInAddress={numberInAddress} ofCustomer={ofCustomer} />
    : <Ticket number={number} numberInAddress={numberInAddress} ofCustomer={ofCustomer} onSignedOut={onSignedOut} />
}

/**
 * A ticket's page that knows only its number, while it loads or when it cannot be shown: the way
 * back and a heading naming the ticket by that number, above what is said instead.
 */
function NumberOnly({ numberInAddress, ofCustomer, children }: {
  numberInAddress: string
  ofCustomer: string | null | undefined
  children?: ReactNode
}) {
  const { t } = useI18n()
  return (
    <>
      <BackToList ofCustomer={ofCustomer} />
      <h1>{t('portal.ticket.heading', { number: numberInAddress })}</h1>
      {children}
    </>
  )
}

/**
 * A ticket that is not among the requester's, whether it exists or not; for a key requester, not
 * among their customer's.
 */
function NotFound({ numberInAddress, ofCustomer }: { numberInAddress: string; ofCustomer: string | null | undefined }) {
  const { t } = useI18n()
  return (
    <NumberOnly numberInAddress={numberInAddress} ofCustomer={ofCustomer}>
      {ofCustomer !== undefined && (
        <p className="empty" role="alert">
          {ofCustomer
            ? t('portal.ticket.notFoundOfCustomer', { number: numberInAddress, customer: ofCustomer })
            : t('portal.ticket.notFound', { number: numberInAddress })}
        </p>
      )}
    </NumberOnly>
  )
}

/** A ticket the requester sees: what it is, where it stands, and its conversation. */
function Ticket({ number, numberInAddress, ofCustomer, onSignedOut }: {
  number: number
  numberInAddress: string
  ofCustomer: string | null | undefined
  onSignedOut: () => void
}) {
  const { t, formatTime, errorText } = useI18n()
  const conversation = useId()
  const load = useCallback((ownRefresh: boolean) => getPortalTicket(number, ownRefresh), [number])
  const { data: ticket, error, reload } = useLoad(load, onSignedOut)
  usePoll(reload)

  // Not found also once shown: the ticket became a parent, say, and the requester sees it no more.
  if (error instanceof Refused && error.status === 404) {
    return <NotFound numberInAddress={numberInAddress} ofCustomer={ofCustomer} />
  }
  if (ticket === null) {
    return (
      <NumberOnly numberInAddress={numberInAddress} ofCustomer={ofCustomer}>
        {error !== null && <p className="error" role="alert">{errorText(error)}</p>}
      </NumberOnly>
    )
  }
  return (
    <>
      <BackToList ofCustomer={ofCustomer} />
      <h1>
        <span className="number">#{ticket.number}</span> {ticket.title}
      </h1>
      <dl className="portal-facts">
        <div>
          <dt>{t('portal.ticket.state')}</dt>
          <dd><span className={`state ${ticket.state}`}>{t(`state.${ticket.state}`)}</span></dd>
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
      {error !== null && <p className="error" role="alert">{errorText(error)}</p>}
      <section className="portal-conversation" aria-labelledby={conversation}>
        <h2 id={conversation}>{t('portal.ticket.conversation')}</h2>
        {ticket.conversation.length === 0
          ? <p className="empty">{t('portal.ticket.noMessages')}</p>
          : (
            <ol className="timeline">
              {ticket.conversation.map((message) => <Message key={message.id} message={message} />)}
            </ol>
          )}
      </section>
      <WriteMessage number={ticket.number} closed={ticket.state === 'closed'} onWritten={reload}
        onSignedOut={onSignedOut} />
    </>
  )
}

/**
 * The form under the conversation where the requester writes a message on the ticket, which counts
 * as one received by e-mail: on a closed ticket it opens a new ticket, which the portal then shows.
 * What is being written stays while the ticket is read again on its timer, and cannot change while it\n * is being sent, so that clearing the field once it is sent loses nothing.
 */
function WriteMessage({ number, closed, onWritten, onSignedOut }: {
  number: number
  closed: boolean
  onWritten: () => Promise<void>
  onSignedOut: () => void
}) {
  const { t, errorText } = useI18n()
  const id = useId()
  const action = useAction(onSignedOut)
  const [body, setBody] = useState('')
  // The browser asks for an empty message; one of spaces only, it does not.
  const [tried, setTried] = useState(false)
  const empty = body.trim() === ''

  function submit(event: FormEvent) {
    event.preventDefault()
    setTried(true)
    if (empty) return
    let landed = number
    void action.run(async () => {
      landed = await writePortalMessage(number, body.trim())
    }).then((ok) => {
      if (!ok) return
      setBody('')
      setTried(false)
      if (landed === number) void onWritten()
      else go(portalTicketHref(landed))
    })
  }

  const refusal = tried && empty ? t('portal.write.empty')
    : action.error === null ? null
      : action.error instanceof Refused && action.error.status === 404 ? t('portal.write.gone')
        : errorText(action.error)

  return (
    <section className="panel portal-write" aria-labelledby={`${id}-heading`}>
      <h2 id={`${id}-heading`}>{t('portal.write.heading')}</h2>
      <form className="stacked" onSubmit={submit}>
        <p className={closed ? 'warning' : 'hint'}>{closed ? t('portal.write.closed') : t('portal.write.intro')}</p>
        <label>
          {t('portal.write.message')}
          <textarea required rows={5} value={body} readOnly={action.busy} onChange={(e) => setBody(e.target.value)} />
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
 * A message of the conversation, in the agents' timeline's look: what the help desk received on
 * the surface, its replies tinted and set in on its side. Each says in its tag which it is.
 */
function Message({ message }: { message: PortalMessage }) {
  const { t, formatTime } = useI18n()
  const reply = message.direction === 'outbound'
  const who = reply
    ? message.author ?? t('portal.message.helpDesk')
    : message.yours ? t('portal.message.you') : message.author ?? '—'
  return (
    <li className={`entry message ${reply ? 'outbound' : 'inbound'}`}>
      <div className="entry-head">
        <span className="tag">{reply ? t('portal.message.reply') : t('portal.message.message')}</span>
        <span className="who">{who}</span>
        <time className="when" dateTime={message.created_at}>{formatTime(message.created_at)}</time>
      </div>
      <p className="body">{message.body}</p>
    </li>
  )
}
