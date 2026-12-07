// The time "16 minutes ago" is counted from, kept current while a page with such times is open.
import { useEffect, useState } from 'react'

/**
 * Now, again every minute while `ticking`. An add-on's panel reads it once for all its values; one
 * that shows no time, as on a ticket, keeps no timer.
 */
export function useNow(ticking: boolean): number {
  const [now, setNow] = useState(() => Date.now())
  useEffect(() => {
    if (!ticking) return
    const timer = setInterval(() => setNow(Date.now()), 60_000)
    return () => clearInterval(timer)
  }, [ticking])
  return now
}
