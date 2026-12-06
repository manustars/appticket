// Reading the tickets an asset's page shows.
import { listTickets, type OwnRefresh, type TicketSummary } from './api/client'
import { notClosed } from './route'

/** How many of its tickets the asset's page shows. */
const shown = 10

/**
 * Up to `shown` of the asset's tickets: those not closed, then the closed ones, each the most
 * recently updated first, as the core lists them. No close time is kept, and a closed ticket is
 * still updated by a note or by its requester's merge or move, so the closed ones are those most
 * recently updated rather than most recently closed. Asked by state, so that closed tickets never
 * push out one that is not, and the closed ones only when there is room for them.
 */
export async function ticketsOfAsset(assetId: string, ownRefresh: OwnRefresh): Promise<TicketSummary[]> {
  const active = await listTickets({ asset: assetId, state: notClosed.join(',') }, ownRefresh)
  if (active.length >= shown) return active.slice(0, shown)
  const closed = await listTickets({ asset: assetId, state: 'closed' }, ownRefresh)
  return [...active, ...closed].slice(0, shown)
}
