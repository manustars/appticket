// The bench's queue as read from the core: the tickets of each state asked for, a page at a time in
// the order of the bench, each state with its own cursor (the ticket list, GET /api/tickets).
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react'
import { listBenchPage, Unauthorized, type OwnRefresh, type TicketQuery, type TicketState } from './api/client'
import { withPage, type Reading, type Readings } from './queue'
import { ticketQuery, ticketsHref, type TicketFilters } from './route'
import { usePoll } from './usePoll'

/** How many rows of a state the queue asks for at a time. */
const pageSize = 30
/** The most rows the core gives in a page. */
const largestPage = 200

/**
 * The tickets of `state` from the first page on, until at least `depth` are read or there are no
 * more: the rows a refresh puts in place of those held, as far as they had been read.
 */
async function readTo(query: TicketQuery, state: TicketState, depth: number, ownRefresh: OwnRefresh): Promise<Reading> {
  let reading: Reading = { rows: [], next: null }
  do {
    const limit = Math.min(largestPage, Math.max(pageSize, depth - reading.rows.length))
    const page = await listBenchPage(query, state, limit, reading.next, ownRefresh)
    reading = { rows: withPage(reading.rows, page.rows), next: page.next }
  } while (reading.next !== null && reading.rows.length < depth)
  return reading
}

export interface Queue {
  /** What is read of each state asked for; null until the first answer for these filters. */
  readings: Readings | null
  /** Why the queue could not be read, or null. */
  error: unknown
  /** The state a page more is being read of, or null. */
  readingOn: TicketState | null
  /** Reads a page more of `state`, after the rows held. */
  more: (state: TicketState) => void
  /** Reads again what is held, after a change the agent made. */
  refresh: () => void
}

/**
 * The queue for `filters`, read when they change, again every few seconds and after `refresh`.
 * Reading again reads every state from its first page as far as it had been read and puts the rows
 * in place at once, so that a ticket that joined behind the place read shows, and one that left
 * goes. One reading runs at a time, each after the one before it; a refresh by the timer that
 * finds one under way is left out, as the next comes soon.
 */
export function useQueue(filters: TicketFilters, onSignedOut: () => void): Queue {
  const key = ticketsHref(filters)
  const [held, setHeld] = useState<{ key: string; readings: Readings } | null>(null)
  const [failure, setFailure] = useState<{ key: string; error: unknown } | null>(null)
  const [readingOn, setReadingOn] = useState<TicketState | null>(null)
  // What the readings start from and are checked against when they end: the filters shown now and
  // the rows held for them.
  const now = useRef({ key, filters, readings: null as Readings | null })
  useLayoutEffect(() => {
    now.current = { key, filters, readings: held?.key === key ? held.readings : null }
  })
  const last = useRef<Promise<void>>(Promise.resolve())
  const waiting = useRef(0)

  /** Runs `reading` after those under way, for the filters shown when its turn comes. */
  const queued = useCallback((reading: (filters: TicketFilters, held: Readings | null) => Promise<Readings | null>) => {
    waiting.current++
    last.current = last.current.then(async () => {
      const { key, filters, readings } = now.current
      try {
        const read = await reading(filters, readings)
        // Filters changed meanwhile have a reading of their own, queued after this one.
        if (read !== null && now.current.key === key) {
          // The next reading may start before these rows are drawn: it starts from them all the same.
          now.current.readings = read
          setHeld({ key, readings: read })
          setFailure(null)
        }
      } catch (error) {
        if (error instanceof Unauthorized) onSignedOut()
        else if (now.current.key === key) setFailure({ key, error })
      } finally {
        waiting.current--
      }
    })
  }, [onSignedOut])

  const read = useCallback((ownRefresh: OwnRefresh = false) => {
    if (ownRefresh && waiting.current > 0) return
    queued(async (filters, held) => {
      const query = ticketQuery(filters)
      const states = await Promise.all(filters.states.map(async (state) =>
        [state, await readTo(query, state, held?.[state]?.rows.length ?? 0, ownRefresh)] as const))
      return Object.fromEntries(states)
    })
  }, [queued])

  // The states a page more is asked of and not read yet: asking again meanwhile, as the end of a
  // group that stays in view does, asks nothing more.
  const asked = useRef(new Set<TicketState>())
  const more = useCallback((state: TicketState) => {
    if (asked.current.has(state)) return
    asked.current.add(state)
    queued(async (filters, held) => {
      const reading = held?.[state]
      try {
        if (!held || !reading?.next) return null
        setReadingOn(state)
        const page = await listBenchPage(ticketQuery(filters), state, pageSize, reading.next)
        return { ...held, [state]: { rows: withPage(reading.rows, page.rows), next: page.next } }
      } finally {
        asked.current.delete(state)
        setReadingOn(null)
      }
    })
  }, [queued])

  // The first reading, and the one for other filters, are the agent's doing.
  useEffect(() => {
    const first = setTimeout(() => read(), 0)
    return () => clearTimeout(first)
  }, [key, read])
  usePoll(read)

  const refresh = useCallback(() => read(), [read])
  return {
    readings: held?.key === key ? held.readings : null,
    error: failure?.key === key ? failure.error : null,
    readingOn,
    more,
    refresh,
  }
}
