// The sections of the bar (Bar.tsx): which an agent sees, which one a page belongs to, and how far
// their box scrolls to keep one in view in a window too narrow for them all, at which ends they go
// on out of view, and at which of them a part is.
import { allowedAdminTabs } from './adminTabs'
import type { Key } from './i18n/catalog'
import {
  adminHref, assetsHref, customersHref, inboxHref, servicesHref, statisticsHref, type Route,
} from './route'
import type { Session } from './session'

export type Section = 'tickets' | 'inbox' | 'assets' | 'customers' | 'services' | 'statistics' | 'admin'

/** The sections in the bar's order; the tickets are at `listHref`, the list as last filtered. */
const sectionsWith = (listHref: string) => [
  { section: 'tickets', label: 'desk.tickets', href: listHref },
  { section: 'inbox', label: 'desk.inbox', href: inboxHref },
  { section: 'assets', label: 'desk.assets', href: assetsHref() },
  { section: 'customers', label: 'desk.customers', href: customersHref },
  { section: 'services', label: 'desk.services', href: servicesHref },
  { section: 'statistics', label: 'desk.statistics', href: statisticsHref() },
  { section: 'admin', label: 'desk.admin', href: adminHref() },
] as const satisfies readonly { section: Section; label: Key; href: string }[]

/**
 * The sections the agent sees, in the bar and in the panel that finds things (Find.tsx): all but
 * the administration when they may see none of its tabs.
 */
export function allowedSections(session: Pick<Session, 'can' | 'allCustomers'>, listHref: string) {
  const sections = sectionsWith(listHref)
  return allowedAdminTabs(session).length > 0 ? sections : sections.filter(({ section }) => section !== 'admin')
}

/** The section the page is in; none for the agent's account, which their menu leads to. */
export function sectionOf(route: Route): Section | null {
  switch (route.view) {
    case 'ticket': case 'newTicket': return 'tickets'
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
 * At which end of the box a part of its content is out of view, less than `room` px clear of that
 * end; empty while it shows.
 */
export function outOfViewAt(
  box: { scrolled: number; shown: number },
  part: { start: number; size: number },
  room: number,
): '' | 'start' | 'end' {
  if (part.start - box.scrolled < room) return 'start'
  return box.scrolled + box.shown - (part.start + part.size) < room ? 'end' : ''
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
