// Refreshes on a timer, which the UI makes on its own whatever the agent does: each one is told to
// send the header hd-refresh, so that the core takes it for no activity and a help desk left open
// in a tab still ends (ADR 0013). Every screen that polls goes through here.
import { useEffect, useLayoutEffect, useRef } from 'react'
import type { OwnRefresh } from './api/client'

/** How often the screens ask the core again: mail is read every few seconds. */
export const pollMs = 10_000

/**
 * Calls `poll(true)` every `everyMs` while the component is shown; `poll` passes the true on to the
 * API functions it calls, as their `ownRefresh`. The latest `poll` is called, and a new one does not
 * restart the timer. The first load, when the screen opens, is the agent's doing and is left to the
 * screen.
 */
export function usePoll(poll: (ownRefresh: OwnRefresh) => unknown, everyMs: number = pollMs): void {
  const latest = useRef(poll)
  useLayoutEffect(() => {
    latest.current = poll
  })
  useEffect(() => {
    const timer = setInterval(() => void latest.current(true), everyMs)
    return () => clearInterval(timer)
  }, [everyMs])
}
