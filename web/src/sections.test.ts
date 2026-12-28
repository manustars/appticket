// Which section of the bar a page belongs to, and how far the sections scroll to show one.
import { describe, expect, it } from 'vitest'
import { parseRoute } from './route'
import type { Permission } from './api/client'
import { allowedSections, moreToShow, outOfViewAt, scrollToShow, sectionOf } from './sections'

describe('the sections an agent sees, in the bar and among the commands', () => {
  const seen = (permissions: Permission[], allCustomers: boolean) =>
    allowedSections({ can: (p) => permissions.includes(p), allCustomers }, '#/tickets?assignee=me')

  it('all of them, the tickets as last filtered', () => {
    const sections = seen(['agents.manage'], true)
    expect(sections.map(({ section }) => section)).toEqual(
      ['tickets', 'inbox', 'assets', 'customers', 'services', 'statistics', 'admin'])
    expect(sections[0].href).toBe('#/tickets?assignee=me')
  })

  it('not the administration, to an agent who may see none of its tabs', () => {
    expect(seen(['agents.manage'], false).map(({ section }) => section)).not.toContain('admin')
  })
})

describe('the section a page belongs to', () => {
  it.each([
    ['the ticket list', '#/tickets', 'tickets'],
    ['a filtered ticket list', '#/tickets?state=open', 'tickets'],
    ['a ticket', '#/tickets/12', 'tickets'],
    ['the panel of a new ticket', '#/tickets/new?asset=a1', 'tickets'],
    ['an address the UI does not know: the ticket list', '#/nowhere', 'tickets'],
    ['the inbox', '#/inbox', 'inbox'],
    ['the asset list', '#/assets', 'assets'],
    ['an asset', '#/assets/a1', 'assets'],
    ['the customers', '#/customers', 'customers'],
    ['a customer', '#/customers/c1', 'customers'],
    ['a requester', '#/requesters/r1', 'customers'],
    ['the import', '#/customers/import', 'customers'],
    ['the services', '#/services', 'services'],
    ['a service', '#/services/s1', 'services'],
    ['the statistics', '#/statistics', 'statistics'],
    ['a tab of the statistics, filtered', '#/statistics/overview?period=7d', 'statistics'],
    ['the administration', '#/admin', 'admin'],
    ['a tab of the administration', '#/admin/roles', 'admin'],
  ])('%s', (_, hash, section) => {
    expect(sectionOf(parseRoute(hash))).toBe(section)
  })

  it('the agent\'s account is in no section', () => {
    expect(sectionOf(parseRoute('#/account'))).toBeNull()
  })
})

describe('how far the sections scroll to show one', () => {
  // The sections' box shows 200 px of its content, from `scrolled`.
  const shown = 200

  it('stays where it is when the section is in view', () => {
    expect(scrollToShow({ scrolled: 50, shown }, { start: 60, size: 80 }, 0)).toBe(50)
  })

  it('goes on until the section\'s end is in view, with the room asked around it', () => {
    expect(scrollToShow({ scrolled: 0, shown }, { start: 180, size: 80 }, 8)).toBe(68)
  })

  it('goes back until the section\'s start is in view, with the room asked around it', () => {
    expect(scrollToShow({ scrolled: 300, shown }, { start: 120, size: 80 }, 8)).toBe(112)
  })

  it('never goes before the start', () => {
    expect(scrollToShow({ scrolled: 40, shown }, { start: 2, size: 80 }, 8)).toBe(0)
  })

  it('keeps less room than asked around a section that would not fit with it: the same at both ends', () => {
    expect(scrollToShow({ scrolled: 0, shown }, { start: 300, size: 180 }, 24)).toBe(290)
    expect(scrollToShow({ scrolled: 600, shown }, { start: 300, size: 180 }, 24)).toBe(290)
  })

  it('shows the start of a section wider than the box', () => {
    expect(scrollToShow({ scrolled: 0, shown }, { start: 300, size: 260 }, 0)).toBe(300)
  })
})

describe('at which ends the sections go on out of view', () => {
  // The sections are 600 px long in all.
  const whole = 600

  it.each([
    ['all of them show: at neither', { scrolled: 0, shown: 600 }, ''],
    ['at the start of a box too narrow: at its end', { scrolled: 0, shown: 200 }, 'end'],
    ['in the middle: at both', { scrolled: 150, shown: 200 }, 'start end'],
    ['scrolled to the end: at its start', { scrolled: 400, shown: 200 }, 'start'],
    ['a fraction of a pixel short of the end, as a zoomed window leaves it: at its start', { scrolled: 399.5, shown: 200 }, 'start'],
  ])('%s', (_, box, ends) => {
    expect(moreToShow({ ...box, whole })).toBe(ends)
  })
})

describe('at which end of its box a part is out of view', () => {
  const part = { start: 200, size: 14 }
  it.each<[string, { scrolled: number; shown: number }, ReturnType<typeof outOfViewAt>]>([
    ['in view', { scrolled: 0, shown: 400 }, ''],
    ['past the end', { scrolled: 0, shown: 150 }, 'end'],
    ['cut by the end', { scrolled: 0, shown: 207 }, 'end'],
    ['too close to the end', { scrolled: 0, shown: 223 }, 'end'],
    ['as clear of the end as asked', { scrolled: 0, shown: 224 }, ''],
    ['before the start', { scrolled: 300, shown: 150 }, 'start'],
    ['too close to the start', { scrolled: 191, shown: 150 }, 'start'],
    ['as clear of the start as asked', { scrolled: 190, shown: 150 }, ''],
  ])('%s', (_, box, end) => {
    expect(outOfViewAt(box, part, 10)).toBe(end)
  })
})
