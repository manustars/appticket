// Which section of the bar a page belongs to, and how far the sections scroll to show one.
import { describe, expect, it } from 'vitest'
import { parseRoute } from './route'
import { scrollToShow, sectionOf } from './sections'

describe('the section a page belongs to', () => {
  it.each([
    ['the ticket list', '#/tickets', 'tickets'],
    ['a filtered ticket list', '#/tickets?state=open', 'tickets'],
    ['a ticket', '#/tickets/12', 'tickets'],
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
    expect(scrollToShow({ scrolled: 50, shown }, { start: 60, size: 80 })).toBe(50)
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

  it('shows the start of a section wider than the box', () => {
    expect(scrollToShow({ scrolled: 0, shown }, { start: 300, size: 260 })).toBe(300)
  })
})
