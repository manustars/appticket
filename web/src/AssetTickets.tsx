// An asset's tickets (ticketsOfAsset.ts reads them): on its page up to ten, on a ticket the others
// up to five, those not closed first, then the latest closed, and the ticket list filtered on the
// asset for all of them.
import { useId } from 'react'
import type { TicketSummary } from './api/client'
import { useI18n } from './i18n/context'
import { Problem } from './Problem'
import { allStates, defaultFilters, ticketHref, ticketsHref } from './route'
import type { Loaded } from './useAction'

/**
 * The panel of the asset's tickets, each a link to it, and "All tickets of this asset". On a ticket
 * (`onTicket`), they are the asset's other tickets, under the asset's own heading.
 */
export function AssetTickets({ assetId, tickets, onTicket = false }: {
  assetId: string
  tickets: Loaded<TicketSummary[]>
  onTicket?: boolean
}) {
  const { t, formatTime } = useI18n()
  const id = useId()
  const list = tickets.data
  const Heading = onTicket ? 'h3' : 'h2'
  return (
    <section className="panel" aria-labelledby={`${id}-title`}>
      <Heading id={`${id}-title`}>{onTicket ? t('ticketAssets.otherTickets') : t('asset.tickets')}</Heading>
      <Problem error={tickets.error} />
      {list?.length === 0 && <p className="empty">{onTicket ? t('ticketAssets.noOtherTickets') : t('asset.noTickets')}</p>}
      {list && list.length > 0 && (
        <>
          <ul className="asset-tickets">
            {list.map((ticket) => (
              <li key={ticket.id}>
                <a href={ticketHref(ticket.number)}>
                  <span className="number">#{ticket.number}</span> {ticket.title}
                </a>
                <time className="when" dateTime={ticket.updated_at}>{formatTime(ticket.updated_at)}</time>
                <p>
                  <span className={`state ${ticket.state}`}>{t(`state.${ticket.state}`)}</span>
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
