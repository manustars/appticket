// The other tickets of the open ticket's requester, as their card shows them (RequesterCard.tsx).
import type { TicketState } from './api/client'
import { notClosed } from './route'

/** How many of them show until the agent asks for them all. */
const shownFirst = 5

/**
 * The requester's tickets that are not closed, as `read` in the core's order, but for the open
 * ticket, `number`: open ones first, then waiting, then resolved. `shown` has the first five, or
 * all of them with `all`; `more` is how many come after the first five.
 */
export function otherTickets<T extends { number: number; state: TicketState }>(
  read: readonly T[],
  number: number,
  all: boolean,
): { shown: T[]; more: number } {
  const others = notClosed.flatMap((state) => read.filter((t) => t.state === state && t.number !== number))
  return { shown: all ? others : others.slice(0, shownFirst), more: Math.max(0, others.length - shownFirst) }
}
