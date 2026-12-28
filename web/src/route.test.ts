// The addresses of the pages with tabs, a customer's, the administration and the statistics: which
// tab an address opens, and the address of each tab; and the period and the filters the statistics'
// address keeps. Which tabs the last two have is in adminTabs.test.ts and statisticsTabs.test.ts.
import { describe, expect, it } from 'vitest'
import {
  adminHref, customerHref, customerTabs, defaultFilters, defaultStatisticsFilters, leadsElsewhere, newSlaHref, newTicketHref, onlyOfTickets, parseRoute, slaHref, statisticsHref, statisticsQuery, ticketQuery, ticketsHref,
  type StatisticsFilters,
} from './route'

describe('the address of the panel of a new ticket', () => {
  it.each([
    ['nothing given', '#/tickets/new', { asset: '', customer: '' }],
    ['a customer given', '#/tickets/new?customer=c1', { asset: '', customer: 'c1' }],
    ['an asset given', '#/tickets/new?asset=a1', { asset: 'a1', customer: '' }],
    ['both given', '#/tickets/new?asset=a1&customer=c1', { asset: 'a1', customer: 'c1' }],
  ])('%s', (_, hash, given) => {
    expect(parseRoute(hash)).toEqual({ view: 'newTicket', ...given })
    expect(newTicketHref(given)).toBe(hash)
  })

  it.each([
    ['a slash after it', '#/tickets/new/', { asset: '', customer: '' }],
    ['spaces, and words it does not know', '#/tickets/new?asset=%20a1%20&title=x', { asset: 'a1', customer: '' }],
    // Kept as it is, for the panel to say that there is no such asset.
    ['an id that is none', '#/tickets/new?asset=..%2Fcustomers', { asset: '../customers', customer: '' }],
  ])('%s', (_, hash, given) => {
    expect(parseRoute(hash)).toEqual({ view: 'newTicket', ...given })
  })
})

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

  it('an SLA, or a new one, is open in its tab', () => {
    const id = '0c5a7f1e-3a52-4c0e-9f43-5a2f6f1f0b11'
    expect(slaHref(id)).toBe(`#/admin/sla/${id}`)
    expect(parseRoute(slaHref(id))).toEqual({ view: 'admin', tab: 'sla', item: id })
    expect(parseRoute(`${slaHref(id)}/`)).toEqual({ view: 'admin', tab: 'sla', item: id })
    expect(parseRoute(newSlaHref)).toEqual({ view: 'admin', tab: 'sla', item: 'new' })
    expect(parseRoute('#/admin/sla')).toEqual({ view: 'admin', tab: 'sla' })
  })

  it.each(['Roles', 'tab2', 'contracts', '%E0'])('%s, not a tab, still opens the administration', (word) => {
    expect(parseRoute(`#/admin/${word}`)).toEqual({ view: 'admin', tab: word })
  })
})

describe('the address of the tickets at risk', () => {
  const filters = { ...defaultFilters, atRisk: true }

  it('names them, alone and with other filters, and asks the core for them', () => {
    expect(ticketsHref(filters)).toBe('#/tickets?at_risk=true')
    expect(parseRoute('#/tickets?at_risk=true')).toEqual({ view: 'tickets', filters })
    const mine = { ...filters, assignee: 'me', q: 'vpn' }
    expect(parseRoute(ticketsHref(mine))).toEqual({ view: 'tickets', filters: mine })
    expect(ticketQuery(filters)).toEqual({ state: 'open,waiting,resolved', at_risk: 'true' })
    expect(ticketQuery(defaultFilters).at_risk).toBeUndefined()
  })

  it.each(['at_risk=', 'at_risk=false', 'at_risk=yes'])('is not one with %s, which the core is not asked', (search) => {
    expect(parseRoute(`#/tickets?${search}`)).toEqual({ view: 'tickets', filters: defaultFilters })
  })
})

describe('the statistics\' address', () => {
  const customer = '0b6f8f3e-52a5-4d0a-9c3e-8d2f1c7a4b10'
  const topic = '7d1c2b3a-1111-4222-8333-944455566677'
  const agent = '5e0a9b7c-2222-4333-8444-a55566677788'
  const filtersOf = (query: string) => {
    const route = parseRoute(`#/statistics?${query}`)
    return route.view === 'statistics' ? route.filters : null
  }

  it('without anything after it is the last 30 days of every ticket, at no tab by name', () => {
    expect(parseRoute('#/statistics')).toEqual({ view: 'statistics', tab: null, filters: defaultStatisticsFilters })
    expect(defaultStatisticsFilters.period).toBe('30d')
    expect(statisticsHref()).toBe('#/statistics')
  })

  it.each<[string, Partial<StatisticsFilters>, string]>([
    ['the period by default', {}, '#/statistics/overview'],
    ['another ready-made period', { period: '12m' }, '#/statistics/overview?period=12m'],
    ['two days', { period: 'dates', from: '2026-11-27', to: '2026-12-26' },
      '#/statistics/overview?from=2026-11-27&to=2026-12-26'],
    ['every filter', { period: '7d', customer, topic, priority: 'high', origin: 'addon', agent },
      `#/statistics/overview?period=7d&customer=${customer}&topic=${topic}&priority=high&origin=addon&agent=${agent}`],
    ['the hours of the clock', { hours: 'clock' }, '#/statistics/overview?hours=clock'],
  ])('keeps %s', (_, change, href) => {
    const filters = { ...defaultStatisticsFilters, ...change }
    expect(statisticsHref('overview', filters)).toBe(href)
    expect(parseRoute(href)).toEqual({ view: 'statistics', tab: 'overview', filters })
  })

  it.each([
    ['a period there is not', 'period=14d'],
    ['the word for two days without them', 'period=dates'],
    ['one day alone', 'from=2026-11-27'],
    ['a day the calendar does not have', 'from=2026-02-30&to=2026-03-05'],
    ['days written in another way', 'from=27/11/2026&to=26/12/2026'],
    ['hours there are not', 'hours=office'],
    ['ids that are none, a priority and an origin there are not', 'customer=c1&topic=%22&priority=blocking&origin=phone'],
  ])('drops what it cannot be: %s', (_, query) => {
    expect(filtersOf(query)).toEqual(defaultStatisticsFilters)
  })

  it('opens the statistics with a slash after the tab, before what follows', () => {
    expect(parseRoute('#/statistics/overview/?period=7d')).toEqual(
      { view: 'statistics', tab: 'overview', filters: { ...defaultStatisticsFilters, period: '7d' } })
  })

  it('asks the core for a ready-made period by its name and for two days as they are', () => {
    expect(statisticsQuery({ ...defaultStatisticsFilters, customer })).toEqual({ period: '30d', customer, hours: 'sla' })
    expect(statisticsQuery({ ...defaultStatisticsFilters, period: 'dates', from: '2026-11-27', to: '2026-12-26' }))
      .toEqual({ from: '2026-11-27', to: '2026-12-26', hours: 'sla' })
  })
})

describe('the filters that only a ticket answers to', () => {
  it.each<[Partial<StatisticsFilters>, boolean]>([
    [{}, false], [{ customer: 'c1', period: '7d', hours: 'clock' }, false],
    [{ topic: 't1' }, true], [{ priority: 'low' }, true], [{ origin: 'mail' }, true], [{ agent: 'a1' }, true],
  ])('%o: %s', (change, only) => {
    expect(onlyOfTickets({ ...defaultStatisticsFilters, ...change })).toBe(only)
  })
})

describe('a change of place', () => {
  it.each([
    ['a ticket opened from the queue', '#/tickets?assignee=me', '#/tickets/12'],
    ['another ticket', '#/tickets/12', '#/tickets/13'],
    ['a ticket opened from another page', '#/assets/a1', '#/tickets/12'],
    ['back to the queue', '#/tickets/12', '#/tickets'],
    ["another tab of a customer's page", '#/customers/c1', '#/customers/c1/assets'],
    ['another tab of the administration', '#/admin/agents', '#/admin/roles'],
    ['another tab of the statistics, with the same filters', '#/statistics?period=week', '#/statistics/sla?period=week'],
    ['another page', '#/inbox', '#/assets'],
    ["a ticket opened in the portal, whose list is at '#/'", '#/', '#/tickets/12'],
  ])('is %s', (_, from, to) => expect(leadsElsewhere(from, to, { panel: true })).toBe(true))

  it.each([
    ['another filter of the queue', '#/tickets', '#/tickets?assignee=me'],
    ['another filter of the assets', '#/assets', '#/assets?q=srv'],
    ['another filter of the statistics', '#/statistics/sla', '#/statistics/sla?period=week'],
    ['the panel of a new ticket, which opens over the page', '#/tickets/12', '#/tickets/new'],
    ['the end of that panel', '#/tickets/new?asset=a1', '#/assets/a1'],
    ['the address it was', '#/tickets/12', '#/tickets/12'],
  ])('is not %s', (_, from, to) => expect(leadsElsewhere(from, to, { panel: true })).toBe(false))

  it.each([
    ['a new ticket, from the list', '#/', '#/tickets/new'],
    ['the list, from a new ticket', '#/tickets/new', '#/'],
    ['the ticket just opened', '#/tickets/new', '#/tickets/12'],
  ])('is %s, in the portal, where a new ticket is a page', (_, from, to) => {
    expect(leadsElsewhere(from, to, { panel: false })).toBe(true)
  })
})
