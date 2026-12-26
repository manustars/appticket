// The sections of the bar (Bar.tsx): which one a page belongs to, and how far their box scrolls to
// keep one in view in a window too narrow for them all, and at which ends they go on out of view.
import type { Route } from './route'

export type Section = 'tickets' | 'inbox' | 'assets' | 'customers' | 'services' | 'statistics' | 'admin'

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
 * already shows, else the least that brings it in. A part that does not fit with that room gets the
 * room there is, the same at both ends; of a part longer than the box, its start shows.
 */
export function scrollToShow(
  box: { scrolled: number; shown: number },
  part: { start: number; size: number },
  room: number,
): number {
  const around = Math.max(0, Math.min(room, (box.shown - part.size) / 2))
  const from = Math.max(0, part.start - around)
  if (from < box.scrolled) return from
  const untilEnd = part.start + part.size + around - box.shown
  return untilEnd > box.scrolled ? Math.min(from, untilEnd) : box.scrolled
}

/**
 * At which ends a box that shows `shown` px from `scrolled` of content `whole` px long has more out
 * of view: `start`, `end`, both or neither, as the words of the bar's `data-more`. A pixel is not
 * more: a zoomed window leaves the box a fraction short of its end.
 */
export function moreToShow(box: { scrolled: number; shown: number; whole: number }): '' | 'start' | 'end' | 'start end' {
  const start = box.scrolled > 1
  const end = box.whole - box.shown - box.scrolled > 1
  return start && end ? 'start end' : start ? 'start' : end ? 'end' : ''
}
