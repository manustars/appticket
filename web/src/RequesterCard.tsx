// The card of the open ticket's requester, at the top of its context: who the agent answers, where
// they are, and what else they are waiting for (.requester-who and
// .requester-tickets in index.css).
import { useCallback, useState } from 'react'
import { getRequester, type OwnRefresh, type TicketDetail } from './api/client'
import { Avatar } from './Avatar'
import { Card } from './Card'
import { DepartedMarker } from './DepartedMarker'
import { useI18n } from './i18n/context'
import { breakAfterAt, requesterLabel } from './people'
import { Problem } from './Problem'
import { otherTickets, ticketsOfRequester } from './requesterTickets'
import { customerHref, requesterHref, ticketHref } from './route'
import { TicketStateMark } from './StateMark'
import { useLoad } from './useAction'
import { usePoll } from './usePoll'

/** What the card shows beside the ticket changes over minutes; the ticket itself is read more often. */
const refreshMs = 60_000

/**
 * The requester's name, which leads to their page, their addresses, their customer and site, and
 * their other tickets that are not closed, each a link: of these, those within the agent's customer
 * access, as the core gives them.
 */
export function RequesterCard({ ticket, requester, onSignedOut }: {
  ticket: TicketDetail
  requester: NonNullable<TicketDetail['requester']>
  onSignedOut: () => void
}) {
  const { t } = useI18n()
  const { id } = requester
  const { customer } = ticket
  // The ticket says at which sites it is, which are its assets' when it links some: the
  // requester's own is on their page. Read again when they move to another customer.
  const loadSite = useCallback(
    (ownRefresh: OwnRefresh) => getRequester(id, ownRefresh).then((r) => (r.customer.id === customer.id ? r.site ?? null : null)),
    [id, customer.id])
  const site = useLoad(loadSite, onSignedOut)
  const loadTickets = useCallback((ownRefresh: OwnRefresh) => ticketsOfRequester(id, ownRefresh), [id])
  const tickets = useLoad(loadTickets, onSignedOut)
  usePoll((ownRefresh) => Promise.all([site.reload(ownRefresh), tickets.reload(ownRefresh)]), refreshMs)
  const [all, setAll] = useState(false)
  const { shown, more } = otherTickets(tickets.data ?? [], ticket.number, all)
  const reading = tickets.data === null && tickets.error === null
  const name = requesterLabel(t, requester.name, requester.email)

  return (
    <Card title={t('ticket.requester')}>
      <div className="requester-who">
        <Avatar name={name} large />
        <div>
          <p className="requester-name">
            <a href={requesterHref(id)}>{breakAfterAt(name)}</a>
            {requester.departed && <DepartedMarker />}
          </p>
          {/* A requester without a name is called by one of their addresses already. */}
          {requester.addresses.filter((address) => address !== name).map((address) => (
            <p key={address}>{breakAfterAt(address)}</p>
          ))}
          <p className="muted">
            <a href={customerHref(customer.id)}>{customer.name}</a>
            {site.data && <>, <a href={customerHref(customer.id, 'sites-and-requesters')}>{site.data.name}</a></>}
          </p>
        </div>
      </div>
      {/* Said before they are read too, so that the card never seems to say that there are none. */}
      {reading && (
        <>
          <h3>{t('requesterCard.otherTickets')}</h3>
          <p className="muted">{t('links.loading')}</p>
        </>
      )}
      {shown.length > 0 && (
        <>
          <h3>{t('requesterCard.otherTickets')}</h3>
          <ul className="requester-tickets">
            {shown.map((other) => (
              <li key={other.number}>
                <a href={ticketHref(other.number)}><span className="number">#{other.number}</span> {other.title}</a>
                <TicketStateMark state={other.state} />
              </li>
            ))}
          </ul>
          {more > 0 && (
            <button type="button" className="link" aria-expanded={all} onClick={() => setAll(!all)}>
              {all ? t('requesterCard.showFewer') : t('requesterCard.showMore', { count: more })}
            </button>
          )}
        </>
      )}
      <Problem error={tickets.error ?? site.error} />
    </Card>
  )
}
