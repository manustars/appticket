// The sections of the bar (Bar.tsx): which one a page belongs to, and how far their box scrolls to
// keep one in view in a window too narrow for them all.
import type { Route } from './route'

export type Section = 'tickets' | 'inbox' | 'assets' | 'customers' | 'services' | 'admin'

/** The section the page is in; none for the agent's account, which their menu leads to. */
export function sectionOf(route: Route): Section | null {
  switch (route.view) {
    case 'ticket': return 'tickets'
    case 'customer': case 'requester': case 'import': return 'customers'
    case 'asset': return 'assets'
    case 'service': return 'services'
    case 'account': return null
    default: return route.view
  }
}

/**
 * Where a box that shows `shown` px of its content from `scrolled` scrolls to, for the part from
 * `start`, `size` px long, to be in view with `room` px around it: where it is when the part
 * already shows, else the least that brings it in. Of a part longer than the box, its start.
 */
export function scrollToShow(
  box: { scrolled: number; shown: number },
  part: { start: number; size: number },
  room = 0,
): number {
  const from = Math.max(0, part.start - room)
  if (from < box.scrolled) return from
  const untilEnd = part.start + part.size + room - box.shown
  return untilEnd > box.scrolled ? Math.min(from, untilEnd) : box.scrolled
}
