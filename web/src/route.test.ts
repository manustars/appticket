// The addresses of the pages with tabs, a customer's and the administration: which tab an address
// opens, and the address of each tab. Which tabs the administration has is in adminTabs.test.ts.
import { describe, expect, it } from 'vitest'
import { adminHref, customerHref, customerTabs, parseRoute } from './route'

describe('the tab of a customer\'s page an address opens', () => {
  it('an address without a tab, as links had before the tabs, names none', () => {
    expect(parseRoute('#/customers/c1')).toEqual({ view: 'customer', id: 'c1', tab: null })
  })

  it.each([
    ['details', '#/customers/c1/details'],
    ['sites-and-requesters', '#/customers/c1/sites-and-requesters'],
    ['assets', '#/customers/c1/assets'],
    ['services', '#/customers/c1/services'],
    ['sla', '#/customers/c1/sla'],
  ] as const)('%s', (tab, hash) => {
    expect(parseRoute(hash)).toEqual({ view: 'customer', id: 'c1', tab })
  })

  it.each([
    ['in small letters', '#/customers/c1/contracts'],
    ['in capitals', '#/customers/c1/SLA'],
    ['with a digit', '#/customers/c1/tab2'],
    ['one of the page\'s in other letters', '#/customers/c1/Details'],
    ['empty', '#/customers/c1/'],
  ])('a tab the page does not have, %s, names none and still opens the customer', (_, hash) => {
    expect(parseRoute(hash)).toEqual({ view: 'customer', id: 'c1', tab: null })
  })

  it('a slash after the tab changes nothing', () => {
    expect(parseRoute('#/customers/c1/details/')).toEqual({ view: 'customer', id: 'c1', tab: 'details' })
    expect(parseRoute('#/customers/c1/contracts/')).toEqual({ view: 'customer', id: 'c1', tab: null })
  })

  it('the import is still the import, not a customer', () => {
    expect(parseRoute('#/customers/import')).toEqual({ view: 'import' })
  })

  it('a slash after the import changes nothing', () => {
    expect(parseRoute('#/customers/import/')).toEqual({ view: 'import' })
  })
})

describe('the address of a customer\'s page', () => {
  it('without a tab is the one links had before the tabs', () => {
    expect(customerHref('c1')).toBe('#/customers/c1')
  })

  it('with a tab is opened by that tab again', () => {
    for (const tab of customerTabs) {
      expect(parseRoute(customerHref('a b/c', tab))).toEqual({ view: 'customer', id: 'a b/c', tab })
    }
  })
})

describe('the tab of the administration an address names', () => {
  it('none, as the bar\'s link', () => {
    expect(parseRoute('#/admin')).toEqual({ view: 'admin', tab: null })
    expect(parseRoute('#/admin/')).toEqual({ view: 'admin', tab: null })
    expect(adminHref()).toBe('#/admin')
  })

  it('a tab by its own address', () => {
    expect(parseRoute('#/admin/remote-sessions')).toEqual({ view: 'admin', tab: 'remote-sessions' })
    expect(adminHref('remote-sessions')).toBe('#/admin/remote-sessions')
  })

  it('a slash after the tab changes nothing', () => {
    expect(parseRoute('#/admin/roles/')).toEqual({ view: 'admin', tab: 'roles' })
  })

  it.each(['Roles', 'tab2', 'contracts', '%E0'])('%s, not a tab, still opens the administration', (word) => {
    expect(parseRoute(`#/admin/${word}`)).toEqual({ view: 'admin', tab: word })
  })
})
