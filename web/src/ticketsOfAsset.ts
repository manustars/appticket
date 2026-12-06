// Reading the tickets an asset's page shows.
import { listTickets, type OwnRefresh, type TicketSummary } from './api/client'
import { notClosed } from './route'

/** How many of its tickets the asset's page shows. */
const shown = 10

/**
 * Up to 10 of the asset's tickets: those not closed, then the closed ones, each the most recently
 * updated first, as the core lists them; a closed ticket changes no more, so its last update is
 * when it was closed. Asked by state, so that closed tickets never push out one that is not, and
 * the closed ones only when there is room for them.
 */
export async function ticketsOfAsset(assetId: string, ownRefresh: OwnRefresh): Promise<TicketSummary[]> {
  const active = await listTickets({ asset: assetId, state: notClosed.join(',') }, ownRefresh)
  if (active.length >= shown) return active.slice(0, shown)
  const closed = await listTickets({ asset: assetId, state: 'closed' }, ownRefresh)
  return [...active, ...closed].slice(0, shown)
}
