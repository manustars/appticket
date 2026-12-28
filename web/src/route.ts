// The view shown, kept in location.hash so that reload and the back button work.
import { useSyncExternalStore } from 'react'
import type { AdminTab } from './adminTabs'
import type { Priority, StatisticsQuery, TicketOrigin, TicketQuery, TicketState } from './api/client'
import { assetGroups, type AssetGroup } from './assetGroups'
import { priorities } from './slaWords'
import { fadeInto } from './viewTransition'

export const allStates: TicketState[] = ['open', 'waiting', 'resolved', 'closed']
/** What the ticket list shows when nothing else is asked for. */
export const notClosed: TicketState[] = ['open', 'waiting', 'resolved']

/** What the ticket list is narrowed to, as the agent picked it. */
export interface TicketFilters {
  /** Never empty, in the order of `allStates`. */
  states: TicketState[]
  /** '' for anyone, else `me`, `none` or an agent's id. */
  assignee: string
  /** '' for every customer, else a customer's id. */
  customer: string
  /** '' for every site, else a site's id: the tickets at that site. */
  site: string
  /** '' for every asset, else an asset's id: the tickets linking that asset. */
  asset: string
  /** '' for every topic, else a topic's id: the tickets that have it or a topic under it. */
  topic: string
  /** Only the tickets at risk now, those with a deadline missed and not ended yet included. */
  atRisk: boolean
  q: string
}

export const defaultFilters: TicketFilters = {
  states: notClosed, assignee: '', customer: '', site: '', asset: '', topic: '', atRisk: false, q: '',
}

/** What the asset list is narrowed to, as the agent picked it; '' does not narrow. */
export interface AssetFilters {
  /** One group alone, as picked by its count box on top of the list. */
  group: AssetGroup | ''
  q: string
  /** A customer's id. */
  customer: string
  /** A site's id, one of the customer's. */
  site: string
  /** An asset kind's id. */
  kind: string
  /** An add-on's name: its source or linked to it. */
  addon: string
  /** Retired assets are left out unless asked for. */
  retired: boolean
}

export const defaultAssetFilters: AssetFilters = {
  group: '', q: '', customer: '', site: '', kind: '', addon: '', retired: false,
}

/** The ready-made periods of the statistics, which end today, and `dates`: from a day to another. */
export const statisticsPeriods = ['7d', '30d', '90d', '12m', 'dates'] as const
export type StatisticsPeriod = (typeof statisticsPeriods)[number]

/** The period, the filters and the hours of the statistics, the same for all its tabs; '' does not narrow. */
export interface StatisticsFilters {
  period: StatisticsPeriod
  /** The first and the last day, `2026-11-27`, of the period `dates`; '' for the others. */
  from: string
  to: string
  /** A customer's id. */
  customer: string
  /** A topic's id: the tickets that have it or a topic under it. */
  topic: string
  priority: Priority | ''
  origin: TicketOrigin | ''
  /** An agent's id: the tickets assigned to them, while figures per agent are on. */
  agent: string
  /** The hours the tickets' times are counted in: those of their SLAs, or the clock's. It narrows nothing. */
  hours: 'sla' | 'clock'
}

export const defaultStatisticsFilters: StatisticsFilters = {
  period: '30d', from: '', to: '', customer: '', topic: '', priority: '', origin: '', agent: '', hours: 'sla',
}

/** In the order the filter offers them. */
export const origins: readonly TicketOrigin[] = ['mail', 'portal', 'addon', 'agent']

export type Route =
  | { view: 'tickets'; filters: TicketFilters }
  | { view: 'inbox' }
  | { view: 'ticket'; number: number }
  /** The panel of a new ticket, over the bench: the asset and the customer it starts from, as the address has them; '' for none. */
  | { view: 'newTicket'; asset: string; customer: string }
  | { view: 'customers' }
  | { view: 'import' }
  /** `tab` null: the first tab, Details, as in a link from before the page had tabs. */
  | { view: 'customer'; id: string; tab: CustomerTab | null }
  | { view: 'requester'; id: string }
  | { view: 'assets'; filters: AssetFilters }
  | { view: 'asset'; id: string }
  | { view: 'services' }
  | { view: 'service'; id: string }
  /** `tab`: the word in the address, null without one; the page knows its tabs (statisticsTabs.tsx). */
  | { view: 'statistics'; tab: string | null; filters: StatisticsFilters }
  /**
   * `tab`: the word in the address, null without one; the page knows its tabs (adminTabs.ts). `item`:
   * what of the tab is open, in the SLA tab alone: an SLA's id, or `new` for one to make.
   */
  | { view: 'admin'; tab: string | null; item?: string }
  | { view: 'account' }

/** The tabs of a customer's page, in the order they are shown. */
export const customerTabs = ['details', 'sites-and-requesters', 'assets', 'services', 'sla'] as const
export type CustomerTab = (typeof customerTabs)[number]

export const ticketHref = (number: number) => `#/tickets/${number}`

/** The panel of a new ticket over the bench, starting from an asset or a customer when given. */
export function newTicketHref({ asset = '', customer = '' }: { asset?: string; customer?: string } = {}): string {
  const params = new URLSearchParams()
  if (asset) params.set('asset', asset)
  if (customer) params.set('customer', customer)
  const query = params.toString()
  return query ? `#/tickets/new?${query}` : '#/tickets/new'
}

/** What a ticket is called where the page says where it goes. */
export const ticketName = (number: number, title: string) => `#${number}, ${title}`
export const inboxHref = '#/inbox'
export const customersHref = '#/customers'
export const importHref = '#/customers/import'
/** A customer's page, at one of its tabs when given. */
export const customerHref = (id: string, tab?: CustomerTab) =>
  `#/customers/${encodeURIComponent(id)}${tab ? `/${tab}` : ''}`
export const requesterHref = (id: string) => `#/requesters/${encodeURIComponent(id)}`
export const assetHref = (id: string) => `#/assets/${encodeURIComponent(id)}`
const assetListHref = '#/assets'
export const servicesHref = '#/services'
export const serviceHref = (id: string) => `#/services/${encodeURIComponent(id)}`
export const adminHref = (tab?: AdminTab) => (tab ? `#/admin/${tab}` : '#/admin')
/** An SLA in the administration, where it is read and edited. */
export const slaHref = (id: string) => `${adminHref('sla')}/${id}`
export const newSlaHref = slaHref('new')
export const accountHref = '#/account'

const sameStates = (a: TicketState[], b: TicketState[]) =>
  a.length === b.length && a.every((s) => b.includes(s))

/** The list's address; the default states are left out, so `#/tickets` is the default view. */
export function ticketsHref(filters: TicketFilters = defaultFilters): string {
  const parts: string[] = []
  if (!sameStates(filters.states, notClosed)) {
    parts.push(`state=${sameStates(filters.states, allStates) ? 'all' : filters.states.join(',')}`)
  }
  if (filters.assignee) parts.push(`assignee=${encodeURIComponent(filters.assignee)}`)
  if (filters.customer) parts.push(`customer=${encodeURIComponent(filters.customer)}`)
  if (filters.site) parts.push(`site=${encodeURIComponent(filters.site)}`)
  if (filters.asset) parts.push(`asset=${encodeURIComponent(filters.asset)}`)
  if (filters.topic) parts.push(`topic=${encodeURIComponent(filters.topic)}`)
  if (filters.atRisk) parts.push('at_risk=true')
  if (filters.q) parts.push(`q=${encodeURIComponent(filters.q)}`)
  return parts.length ? `#/tickets?${parts.join('&')}` : '#/tickets'
}

/** What the core is asked for; every state is the same as not narrowing by state. */
export function ticketQuery(filters: TicketFilters): TicketQuery {
  return {
    state: sameStates(filters.states, allStates) ? undefined : filters.states.join(','),
    assignee: filters.assignee || undefined,
    customer: filters.customer || undefined,
    site: filters.site || undefined,
    asset: filters.asset || undefined,
    topic: filters.topic || undefined,
    at_risk: filters.atRisk ? 'true' : undefined,
    q: filters.q || undefined,
  }
}

/** The asset list's address, `#/assets` without filters. */
export function assetsHref(filters: AssetFilters = defaultAssetFilters): string {
  const params = new URLSearchParams()
  if (filters.group) params.set('group', filters.group)
  if (filters.customer) params.set('customer', filters.customer)
  if (filters.site) params.set('site', filters.site)
  if (filters.kind) params.set('kind', filters.kind)
  if (filters.addon) params.set('addon', filters.addon)
  if (filters.retired) params.set('retired', 'true')
  if (filters.q) params.set('q', filters.q)
  const query = params.toString()
  return query ? `${assetListHref}?${query}` : assetListHref
}

function parseAssetFilters(search: string): AssetFilters {
  const params = new URLSearchParams(search)
  const group = params.get('group')?.trim()
  return {
    // An unknown group shows them all rather than none.
    group: assetGroups.find((g) => g === group) ?? '',
    q: params.get('q')?.trim() ?? '',
    customer: params.get('customer')?.trim() ?? '',
    site: params.get('site')?.trim() ?? '',
    kind: params.get('kind')?.trim() ?? '',
    addon: params.get('addon')?.trim() ?? '',
    retired: params.get('retired')?.trim() === 'true',
  }
}

/** The statistics' address, at one of the tabs when given; the default period and hours are left out. */
export function statisticsHref(tab?: string, filters: StatisticsFilters = defaultStatisticsFilters): string {
  const params = new URLSearchParams()
  if (filters.period === 'dates') {
    params.set('from', filters.from)
    params.set('to', filters.to)
  } else if (filters.period !== defaultStatisticsFilters.period) {
    params.set('period', filters.period)
  }
  if (filters.customer) params.set('customer', filters.customer)
  if (filters.topic) params.set('topic', filters.topic)
  if (filters.priority) params.set('priority', filters.priority)
  if (filters.origin) params.set('origin', filters.origin)
  if (filters.agent) params.set('agent', filters.agent)
  if (filters.hours !== defaultStatisticsFilters.hours) params.set('hours', filters.hours)
  const query = params.toString()
  return `#/statistics${tab ? `/${tab}` : ''}${query ? `?${query}` : ''}`
}

/** Whether a filter is on what only a ticket has, unlike a customer: what is on no ticket is then not counted. */
export const onlyOfTickets = ({ topic, priority, origin, agent }: Pick<StatisticsQuery, 'topic' | 'priority' | 'origin' | 'agent'>) =>
  Boolean(topic || priority || origin || agent)

/** What the core is asked for. */
export function statisticsQuery({ period, from, to, customer, topic, priority, origin, agent, hours }: StatisticsFilters): StatisticsQuery {
  return {
    ...(period === 'dates' ? { from, to } : { period }),
    customer: customer || undefined,
    topic: topic || undefined,
    priority: priority || undefined,
    origin: origin || undefined,
    agent: agent || undefined,
    hours,
  }
}

/** Whether `text` is a day of the calendar written `2026-11-27`. */
const isDay = (text: string) => {
  const at = /^\d{4}-\d{2}-\d{2}$/.test(text) ? Date.parse(text) : NaN
  // The 30th of February is read as a day of March, which is written in another way.
  return !Number.isNaN(at) && new Date(at).toISOString().startsWith(text)
}

const isId = (text: string) => /^[\da-f]{8}(-[\da-f]{4}){3}-[\da-f]{12}$/i.test(text)

/**
 * What the address asks for. A word, a day or an id that is none is dropped rather than sent, as the
 * core refuses it; two days that make no period stay, for the page to say why.
 */
function parseStatisticsFilters(search: string): StatisticsFilters {
  const params = new URLSearchParams(search)
  const given = (name: string) => params.get(name)?.trim() ?? ''
  const [from, to] = [given('from'), given('to')]
  const days = isDay(from) && isDay(to)
  const period = statisticsPeriods.find((p) => p === given('period') && p !== 'dates')
  return {
    ...(days ? { period: 'dates', from, to } : { period: period ?? defaultStatisticsFilters.period, from: '', to: '' }),
    customer: isId(given('customer')) ? given('customer') : '',
    topic: isId(given('topic')) ? given('topic') : '',
    priority: priorities.find((p) => p === given('priority')) ?? '',
    origin: origins.find((o) => o === given('origin')) ?? '',
    agent: isId(given('agent')) ? given('agent') : '',
    hours: given('hours') === 'clock' ? 'clock' : defaultStatisticsFilters.hours,
  }
}

function parseFilters(search: string): TicketFilters {
  const params = new URLSearchParams(search)
  const state = params.get('state')
  // Unknown states are dropped rather than sent: the core refuses them.
  const states = state === 'all'
    ? allStates
    : allStates.filter((s) => state?.split(',').map((p) => p.trim()).includes(s))
  return {
    states: states.length ? states : notClosed,
    assignee: params.get('assignee')?.trim() ?? '',
    customer: params.get('customer')?.trim() ?? '',
    site: params.get('site')?.trim() ?? '',
    asset: params.get('asset')?.trim() ?? '',
    topic: params.get('topic')?.trim() ?? '',
    atRisk: params.get('at_risk')?.trim() === 'true',
    q: params.get('q')?.trim() ?? '',
  }
}

export function parseRoute(hash: string): Route {
  if (hash === inboxHref) return { view: 'inbox' }
  if (hash === assetListHref) return { view: 'assets', filters: defaultAssetFilters }
  const assets = /^#\/assets\?(.*)$/.exec(hash)
  if (assets) return { view: 'assets', filters: parseAssetFilters(assets[1]) }
  if (hash === customersHref) return { view: 'customers' }
  // With a slash after it too: the customer's pattern below would take it for a customer.
  if (hash === importHref || hash === `${importHref}/`) return { view: 'import' }
  if (hash === servicesHref) return { view: 'services' }
  if (hash === accountHref) return { view: 'account' }
  // Whatever tab it names, however spelled, it is the administration; a slash after changes nothing.
  const admin = /^#\/admin(?:\/([^/?#]*)\/?)?$/.exec(hash)
  if (admin) return { view: 'admin', tab: admin[1] || null }
  const sla = /^#\/admin\/sla\/([^/?#]+)\/?$/.exec(hash)
  if (sla) return { view: 'admin', tab: 'sla', item: sla[1] }
  // Likewise the statistics, with what they are narrowed to after it.
  const statistics = /^#\/statistics(?:\/([^/?#]*)\/?)?(?:\?(.*))?$/.exec(hash)
  if (statistics) {
    return { view: 'statistics', tab: statistics[1] || null, filters: parseStatisticsFilters(statistics[2] ?? '') }
  }
  const ticket = /^#\/tickets\/(\d+)$/.exec(hash)
  if (ticket) return { view: 'ticket', number: Number(ticket[1]) }
  const newTicket = /^#\/tickets\/new\/?(?:\?(.*))?$/.exec(hash)
  if (newTicket) {
    const params = new URLSearchParams(newTicket[1] ?? '')
    return { view: 'newTicket', asset: params.get('asset')?.trim() ?? '', customer: params.get('customer')?.trim() ?? '' }
  }
  // A tab the page does not have, however it is spelled, opens the customer at its first one
  // rather than nothing; a slash after the tab changes nothing.
  const customer = /^#\/customers\/([^/?#]+)(?:\/([^/?#]*)\/?)?$/.exec(hash)
  if (customer) {
    const tab = customerTabs.find((t) => t === customer[2])
    return { view: 'customer', id: decodeURIComponent(customer[1]), tab: tab ?? null }
  }
  const requester = /^#\/requesters\/([^/?#]+)$/.exec(hash)
  if (requester) return { view: 'requester', id: decodeURIComponent(requester[1]) }
  const asset = /^#\/assets\/([^/?#]+)$/.exec(hash)
  if (asset) return { view: 'asset', id: decodeURIComponent(asset[1]) }
  const service = /^#\/services\/([^/?#]+)$/.exec(hash)
  if (service) return { view: 'service', id: decodeURIComponent(service[1]) }
  const tickets = /^#\/tickets\?(.*)$/.exec(hash)
  return { view: 'tickets', filters: tickets ? parseFilters(tickets[1]) : defaultFilters }
}

export function go(href: string) {
  window.location.hash = href
}

/** Shows `href` in place of the current address, without a new entry in the history. */
export function replace(href: string) {
  window.location.replace(href)
}

/** Which page, which of its tabs or which ticket an address opens, whatever it is filtered by. */
function placeOf(route: Route): string {
  const which = [
    'number' in route && route.number, 'id' in route && route.id, 'tab' in route && route.tab, 'item' in route && route.item,
  ]
  return [route.view, ...which.map((part) => part || '')].join('/')
}

/**
 * Whether going from one address to the other is a change of place, which is seen to happen: not
 * another filter of the same page, nor a new ticket where its panel opens over the page (`panel`),
 * as in the agents' UI. In the portal it is a page of its own.
 */
export function leadsElsewhere(from: string, to: string, { panel }: { panel: boolean }): boolean {
  const [before, after] = [parseRoute(from), parseRoute(to)]
  if (panel && (before.view === 'newTicket' || after.view === 'newTicket')) return false
  return placeOf(before) !== placeOf(after)
}

/** The address that asks before it is left (holdAddress), if any. */
let held: { hash: string; mayLeave: () => boolean } | null = null
const watchers = new Set<() => void>()
/** The address the page still shows while the browser gets ready to change it (viewTransition.ts), if any. */
let shown: string | null = null
/** Whether a new ticket opens in a panel over the page: not in the portal, which says so (useHash). */
let newTicketInPanel = true

function draw() {
  shown = null
  for (const changed of watchers) changed()
}

function hashChanged(event: HashChangeEvent) {
  if (held && window.location.hash !== held.hash) {
    if (!held.mayLeave()) {
      // By then the address has changed already, as by the browser's Back: put back on top of where
      // that led, it leaves the way back as it was.
      go(held.hash)
      return
    }
    held = null
  }
  // Put back where leaving was refused, the page has shown that address all along.
  const from = shown ?? held?.hash ?? new URL(event.oldURL).hash
  if (!leadsElsewhere(from, window.location.hash, { panel: newTicketInPanel })) {
    draw()
    return
  }
  shown = from
  fadeInto(draw)
}

function subscribe(onChange: () => void) {
  newTicketInPanel = true
  return watch(onChange)
}

function subscribeInPortal(onChange: () => void) {
  newTicketInPanel = false
  return watch(onChange)
}

function watch(onChange: () => void) {
  if (watchers.size === 0) window.addEventListener('hashchange', hashChanged)
  watchers.add(onChange)
  return () => {
    watchers.delete(onChange)
    if (watchers.size === 0) window.removeEventListener('hashchange', hashChanged)
  }
}

/**
 * While what is on the page would be lost by leaving its address: a change of it, by the browser's
 * Back too, asks `mayLeave` first and shows nothing else when refused, and the browser asks on its
 * own before the page is closed or loaded again. Returns what lets it go.
 */
export function holdAddress(mayLeave: () => boolean): () => void {
  const mine = { hash: window.location.hash, mayLeave }
  held = mine
  const unload = (e: BeforeUnloadEvent) => e.preventDefault()
  window.addEventListener('beforeunload', unload)
  return () => {
    if (held === mine) held = null
    window.removeEventListener('beforeunload', unload)
  }
}

const hashNow = () => held?.hash ?? shown ?? window.location.hash

/** The address after `#`, following links and the back button. */
export const useHash = (): string => useSyncExternalStore(subscribe, hashNow)

/** The same in the portal, which routes on it too and shows a new ticket on a page of its own. */
export const usePortalHash = (): string => useSyncExternalStore(subscribeInPortal, hashNow)

export function useRoute(): Route {
  const hash = useHash()
  // Parsed once per address, so that the filters keep their identity between renders.
  return routeOf(hash)
}

let cached: { hash: string; route: Route } | null = null
function routeOf(hash: string): Route {
  if (cached?.hash !== hash) cached = { hash, route: parseRoute(hash) }
  return cached.route
}
