// The instant the words for a ticket's nearest deadline are told at.
import { useEffect, useState } from 'react'
import type { TicketDetail } from './api/client'
import { wordsChangeIn } from './deadlineWords'

/**
 * Now, again just as the words for the ticket's nearest deadline change by themselves, so that one that
 * is past never reads as still to come, whether or not the core answers meanwhile; and never before
 * `since`, the instant the bench counts its waits from. Only what tells the deadline is drawn again.
 */
export function useDeadlineNow(ticket: Pick<TicketDetail, 'deadlines' | 'sla'>, since: number): number {
  const [tick, setTick] = useState(() => Date.now())
  const now = Math.max(tick, since)
  const changeIn = wordsChangeIn(ticket, now)
  useEffect(() => {
    if (changeIn === null) return
    const timer = setTimeout(() => setTick(Date.now()), Math.max(0, now + changeIn - Date.now()))
    return () => clearTimeout(timer)
  }, [now, changeIn])
  return now
}
