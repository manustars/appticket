// The bench's queue as read from the core: the tickets of each state asked for, a page at a time in
// the order of the bench, each state with its own cursor (the ticket list, GET /api/tickets).
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react'
import { listBenchPage, Unauthorized, type OwnRefresh, type TicketDetail, type TicketQuery, type TicketState } from './api/client'
import { ticketsPut, withPage, withTicket, type Reading, type Readings } from './queue'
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
  /**
   * Reads a page more of `state`, after the rows held. `byItself` says that nobody pressed for it:
   * the end of a group came into view, which a refresh can cause with nobody at the desk, so the
   * request is one of the UI's own and no activity of the agent's (ADR 0013). That is how nearly
   * every page is asked; a press asks for one, as the agent's activity, only where the page the end
   * in view asked for failed.
   */
  more: (state: TicketState, byItself?: boolean) => void
  /** Reads again what is held, after a change the agent made. */
  refresh: () => void
  /**
   * Shows the open ticket, as its page has just read it, on its row: at once, where reading the
   * queue again waits for the readings under way and, now and then, for an add-on.
   */
  put: (ticket: TicketDetail) => void
}

/**
 * The queue for `filters`, read when they change, again every few seconds and after `refresh`.
 * Reading again reads every state from its first page as far as it had been read and puts the rows
 * in place at once, so that a ticket that joined behind the place read shows, and one that left
 * goes. Nothing bounds that depth but the rows the agent read on to: it starts again from one page
 * with other filters and when the bench is opened anew, and until then every refresh asks for as
 * many rows as are held, 200 a request at most. One reading runs at a time, each after the one
 * before it; a refresh by the timer that finds one under way is left out, as the next comes soon.
 * A request that never ends is given up after a while (api/client.ts), so that it cannot hold the
 * readings behind it for good.
 */
export function useQueue(filters: TicketFilters, onSignedOut: () => void): Queue {
  const key = ticketsHref(filters)
  const [held, setHeld] = useState<{ key: string; readings: Readings } | null>(null)
  const [failure, setFailure] = useState<{ key: string; error: unknown } | null>(null)
  // With the filters it is for: a page more still under way when they change is not theirs.
  const [readingOn, setReadingOn] = useState<{ key: string; state: TicketState } | null>(null)
  // What the readings start from and are checked against when they end: the filters shown now and
  // the rows held for them.
  const shown = useRef({ key, filters, readings: null as Readings | null })
  useLayoutEffect(() => {
    shown.current = { key, filters, readings: held?.key === key ? held.readings : null }
  })
  // The tickets read since the reading under way was asked for: its answer may have them as they
  // were, and must not bring that back.
  const [tickets] = useState(ticketsPut)
  /** The readings under way and those waiting for them, one after the other. */
  const chain = useRef<Promise<void>>(Promise.resolve())
  const waiting = useRef(0)

  /** Runs `job` after the readings under way, for the filters shown when its turn comes. */
  const queued = useCallback((job: (filters: TicketFilters, rows: Readings | null, key: string) => Promise<Readings | null>) => {
    waiting.current++
    chain.current = chain.current.then(async () => {
      const { key, filters, readings } = shown.current
      tickets.asked()
      try {
        const read = await job(filters, readings, key)
        const answer = read && tickets.on(read)
        // Filters changed meanwhile have a reading of their own, queued after this one.
        if (answer !== null && shown.current.key === key) {
          // The next reading may start before these rows are drawn: it starts from them all the same.
          shown.current.readings = answer
          setHeld({ key, readings: answer })
          setFailure(null)
        }
      } catch (error) {
        if (error instanceof Unauthorized) onSignedOut()
        else if (shown.current.key === key) setFailure({ key, error })
      } finally {
        waiting.current--
      }
    })
  }, [onSignedOut, tickets])

  const read = useCallback((ownRefresh: OwnRefresh = false) => {
    if (ownRefresh && waiting.current > 0) return
    queued(async (filters, rows) => {
      const query = ticketQuery(filters)
      const states = await Promise.all(filters.states.map(async (state) =>
        [state, await readTo(query, state, rows?.[state]?.rows.length ?? 0, ownRefresh)] as const))
      return Object.fromEntries(states)
    })
  }, [queued])

  // The states a page more is asked of and not read yet: asking again meanwhile, as the end of a
  // group that stays in view does, asks nothing more. So a press while the page the end in view
  // asked for is being read asks nothing either, and is no request to count.
  const moreAsked = useRef(new Set<TicketState>())
  const more = useCallback((state: TicketState, byItself: boolean = false) => {
    if (moreAsked.current.has(state)) return
    moreAsked.current.add(state)
    queued(async (filters, rows, key) => {
      const reading = rows?.[state]
      try {
        if (!rows || !reading?.next) return null
        setReadingOn({ key, state })
        const page = await listBenchPage(ticketQuery(filters), state, pageSize, reading.next, byItself)
        return { ...rows, [state]: { rows: withPage(reading.rows, page.rows), next: page.next } }
      } finally {
        moreAsked.current.delete(state)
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
  const put = useCallback((ticket: TicketDetail) => {
    tickets.put(ticket)
    const { key, readings } = shown.current
    if (!readings) return
    const after = withTicket(readings, ticket)
    if (after === readings) return
    shown.current.readings = after
    setHeld({ key, readings: after })
  }, [tickets])
  return {
    readings: held?.key === key ? held.readings : null,
    error: failure?.key === key ? failure.error : null,
    readingOn: readingOn?.key === key ? readingOn.state : null,
    more,
    refresh,
    put,
  }
}
