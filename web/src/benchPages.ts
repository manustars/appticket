// Reading the core's ticket list in the order of the bench a page at a time: for the queue
// (useQueue.ts) and for a requester's other tickets (requesterTickets.ts).
import { listBenchPage, type OwnRefresh, type TicketQuery, type TicketState } from './api/client'
import { withPage, type Reading } from './queue'

/** How many rows of a state the queue asks for at a time. */
export const pageSize = 30
/** The most rows the core gives in a page. */
const largestPage = 200

/**
 * The tickets of `state`, one or several, from the first page on, until at least `depth` are read or
 * there are no more: for the queue the rows a refresh puts in place of those held, as far as they
 * had been read.
 */
export async function readTo(
  query: TicketQuery, state: TicketState | readonly TicketState[], depth: number, ownRefresh: OwnRefresh,
): Promise<Reading> {
  let reading: Reading = { rows: [], next: null }
  do {
    const limit = Math.min(largestPage, Math.max(pageSize, depth - reading.rows.length))
    const page = await listBenchPage(query, state, limit, reading.next, ownRefresh)
    reading = { rows: withPage(reading.rows, page.rows), next: page.next }
  } while (reading.next !== null && reading.rows.length < depth)
  return reading
}
