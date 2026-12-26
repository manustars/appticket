// The other tickets of the open ticket's requester, as their card shows them (RequesterCard.tsx).
import { listBenchPage, type OwnRefresh, type TicketSummary } from './api/client'
import { withPage } from './queue'
import { notClosed } from './route'

/** The most rows the core gives in a page. */
const largestPage = 200

/**
 * Every ticket of the requester that is not closed, within the agent's customer access, in the
 * order of the bench: open ones first, then waiting, then resolved. One page nearly always holds
 * them; the pages after it are read too, so that the card never counts fewer than there are.
 */
export async function ticketsOfRequester(id: string, ownRefresh: OwnRefresh): Promise<TicketSummary[]> {
  let rows: TicketSummary[] = []
  let cursor: string | null = null
  do {
    const page = await listBenchPage({ requester: id }, notClosed, largestPage, cursor, ownRefresh)
    rows = withPage(rows, page.rows)
    cursor = page.next
  } while (cursor !== null)
  return rows
}

/** How many of them show until the agent asks for them all. */
const shownFirst = 5

/**
 * The requester's tickets `read` but for the open ticket, `number`: `shown` has the first five, or
 * all of them with `all`; `more` is how many come after the first five.
 */
export function otherTickets<T extends { number: number }>(read: readonly T[], number: number, all: boolean): { shown: T[]; more: number } {
  const others = read.filter((t) => t.number !== number)
  return { shown: all ? others : others.slice(0, shownFirst), more: Math.max(0, others.length - shownFirst) }
}
