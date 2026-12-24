// An asset's tickets (ticketsOfAsset.ts reads them): on its page up to ten, on a ticket the others
// up to five, those not closed first, then the latest closed, and the ticket list filtered on the
// asset for all of them.
import { useId } from 'react'
import type { TicketSummary } from './api/client'
import { useI18n } from './i18n/context'
import { ShortInstant } from './Instant'
import { Problem } from './Problem'
import { TicketStateMark } from './StateMark'
import { allStates, defaultFilters, ticketHref, ticketsHref } from './route'
import type { Loaded } from './useAction'

/**
 * The panel of the asset's tickets, each a link to it and, beside the link, when it was updated in
 * short, its exact time when pressed; then "All tickets of this asset". Under the caller's title and
 * with its words for none: on a ticket they are the asset's other tickets.
 */
export function AssetTickets({ assetId, tickets, title, empty, level = 2 }: {
  assetId: string
  tickets: Loaded<TicketSummary[]>
  title: string
  empty: string
  /** Its title's heading level: 3 under the asset's own heading on a ticket. */
  level?: 2 | 3
}) {
  const { t } = useI18n()
  const id = useId()
  const list = tickets.data
  const Heading = level === 3 ? 'h3' : 'h2'
  return (
    <section className="panel" aria-labelledby={`${id}-title`}>
      <Heading id={`${id}-title`}>{title}</Heading>
      <Problem error={tickets.error} />
      {list?.length === 0 && <p className="empty">{empty}</p>}
      {list && list.length > 0 && (
        <>
          <ul className="asset-tickets">
            {list.map((ticket) => (
              <li key={ticket.id}>
                <a href={ticketHref(ticket.number)}>
                  <span className="number">#{ticket.number}</span> {ticket.title}
                </a>
                <span className="when"><ShortInstant at={ticket.updated_at} /></span>
                <p>
                  <TicketStateMark state={ticket.state} />
                  <span className="muted">{ticket.assignee_name ?? t('asset.ticketUnassigned')}</span>
                </p>
              </li>
            ))}
          </ul>
          {/* Every state: the page shows closed tickets too. */}
          <a href={ticketsHref({ ...defaultFilters, states: allStates, asset: assetId })}>{t('asset.allTickets')}</a>
        </>
      )}
    </section>
  )
}
