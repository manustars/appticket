// The time "16 minutes ago" is counted from, and by which a short time is today's or not, kept
// current while a page with such times is open.
import { useEffect, useState } from 'react'

/**
 * Now, again every minute, and never before `since`: a panel opens before its
 * add-on answers, and an answer read at the minute's end would otherwise count 40 minutes ago as
 * 39. An add-on's panel reads it once for all its values, and so do a ticket's assets. In the lists
 * each short time reads it by itself (ShortInstant).
 */
export function useNow(since = 0): number {
  const [now, setNow] = useState(() => Date.now())
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 60_000)
    return () => clearInterval(timer)
  }, [])
  return Math.max(now, since)
}
