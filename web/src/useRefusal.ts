import { useState } from 'react'
import type { TicketDetail } from './api/client'
import { followRefusal, noRefusal, refusalToShow } from './contextRules'

/**
 * Why the last change made from a card of the ticket's context was refused, while it is worth
 * saying; null else. `offered` is whether the card offers the change now.
 */
export function useRefusal(error: unknown, ticket: TicketDetail, offered: boolean): unknown {
  const [last, setLast] = useState(() => noRefusal(ticket))
  const now = followRefusal(last, error, ticket, offered)
  if (now !== last) setLast(now)
  return refusalToShow(now, offered)
}
