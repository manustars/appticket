// The requester's tickets in the portal (docs/domain-rules.md, "Portal"): the list, filtered by
// state, and each ticket with its conversation. The core gives the portal only what the requester
// may read: no notes, nor where the help desk's replies went.
import { useCallback, useEffect, useId, type ReactNode } from 'react'
import {
  getPortalTicket,
  listPortalTickets,
  Refused,
  type PortalMessage,
  type TicketState,
} from '../api/client'
import { useI18n } from '../i18n/context'
import { inLocale } from '../i18n/locale'
import { allStates, notClosed } from '../route'
import { useLoad } from '../useAction'
import { usePoll } from '../usePoll'
import { portalHomeHref, portalTicketHref } from './route'

/** The states the list may show, as the requester picks them. */
export type Shown = 'notClosed' | 'closed' | 'all'

const shownStates: Record<Shown, TicketState[]> = {
  notClosed,
  closed: ['closed'],
  all: allStates,
}

const shownLabels = {
  notClosed: 'portal.filter.notClosed',
  closed: 'portal.filter.closed',
  all: 'portal.filter.all',
} as const

/** The topic's path in the portal's language; a ticket without one shows none. */
function TopicPath({ path }: { path: Record<string, string> }) {
  const { locale } = useI18n()
  return inLocale(path, locale)
}

/** The tickets the requester sees, in the states picked, the last changed first. */
export function TicketList({ shown, onShow, onSignedOut }: {
  shown: Shown
  onShow: (shown: Shown) => void
  onSignedOut: () => void
}) {
  const { t, formatTime, errorText } = useI18n()
  const heading = useId()
  const load = useCallback((ownRefresh: boolean) => listPortalTickets(shownStates[shown], ownRefresh), [shown])
  const { data: tickets, error, reload } = useLoad(load, onSignedOut)
  usePoll(reload)

  return (
    <section className="panel portal-tickets" aria-labelledby={heading}>
      <h2 id={heading}>{t('portal.tickets')}</h2>
      <Pills label={t('portal.filter.label')}>
        {(Object.keys(shownLabels) as Shown[]).map((choice) => (
          <button key={choice} type="button" className="pill" aria-pressed={shown === choice}
            onClick={() => onShow(choice)}>
            {t(shownLabels[choice])}
          </button>
        ))}
      </Pills>
      {error !== null && <p className="error" role="alert">{errorText(error)}</p>}
      {tickets !== null && tickets.length === 0 && (
        <p className="empty">{shown === 'all' ? t('portal.tickets.none') : t('portal.tickets.noneHere')}</p>
      )}
      {tickets !== null && tickets.length > 0 && (
        <ul className="portal-ticket-list">
          {tickets.map((ticket) => (
            <li key={ticket.number} className={ticket.state}>
              <a href={portalTicketHref(ticket.number)}>
                <span className="number">#{ticket.number}</span>
                <span className="main">
                  <span className="title">{ticket.title}</span>
                  {ticket.topic && (
                    <span className="topic">
                      <span className="visually-hidden">{t('portal.ticket.topic')}: </span>
                      <TopicPath path={ticket.topic} />
                    </span>
                  )}
                </span>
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

/** A filter's choices as a row of pills, named by the filter's label, as in the agents' list. */
function Pills({ label, children }: { label: string; children: ReactNode }) {
  const id = useId()
  return (
    <div className="filter-pills">
      <span id={id}>{label}</span>
      <div role="group" aria-labelledby={id}>{children}</div>
    </div>
  )
}

/** A ticket the requester sees: what it is, where it stands, and its conversation. */
export function TicketPage({ number, onSignedOut }: { number: number; onSignedOut: () => void }) {
  const { t, formatTime, errorText } = useI18n()
  const conversation = useId()
  const load = useCallback((ownRefresh: boolean) => getPortalTicket(number, ownRefresh), [number])
  const { data: ticket, error, reload } = useLoad(load, onSignedOut)
  usePoll(reload)
  // A ticket opens at its top, wherever the list was scrolled to.
  useEffect(() => window.scrollTo(0, 0), [number])

  const back = <a className="back" href={portalHomeHref}>{t('portal.ticket.back')}</a>
  // Not found also once shown: the ticket became a parent, say, and the requester sees it no more.
  const notFound = error instanceof Refused && error.status === 404
  if (notFound || (error !== null && ticket === null)) {
    return (
      <>
        {back}
        <p className={notFound ? 'empty' : 'error'} role="alert">
          {notFound ? t('portal.ticket.notFound', { number }) : errorText(error)}
        </p>
      </>
    )
  }
  if (ticket === null) return back
  return (
    <>
      {back}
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
            <dd><TopicPath path={ticket.topic} /></dd>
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
    </>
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
