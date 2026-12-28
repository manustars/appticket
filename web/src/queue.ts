// What the bench's queue says, apart from how it is drawn (Bench.tsx): the groups its rows go in,
// how a page of rows joins those already read, which ticket is open beside it, which of its filters
// are in force, what it says when it is empty, and the words for how long a ticket has waited, since
// when it waits and when it was resolved, in the agent's language.
import type { TicketDetail, TicketState, TicketSummary } from './api/client'
import { dayOf, shortTime, timeOfDay } from './dates'
import type { Locale } from './i18n/locale'
import type { I18n } from './i18n/translate'
import { allStates, defaultFilters, notClosed, ticketsHref, type TicketFilters } from './route'

const minute = 60_000
const hour = 60 * minute
const day = 24 * hour

/** How long ago a ticket was resolved at most for the queue to show it among the resolved ones. */
export const resolvedWithinMs = 7 * day
/** The wait past which an open ticket's row says it in the colour of what asks for attention. */
const longWaitMs = 2 * hour

/**
 * The tickets of one state as far as the queue has read them, in the order of the bench, and the
 * cursor of the page after them, null when there is none.
 */
export interface Reading {
  rows: TicketSummary[]
  next: string | null
}

/** What the queue has read of each state it asked for. */
export type Readings = Partial<Record<TicketState, Reading>>

/**
 * The queue's groups: the open tickets, which wait for the help desk; the waiting ones; those
 * resolved in the last 7 days; and, only when the state filter asks for them, the tickets resolved
 * earlier and the closed ones.
 */
export type GroupName = 'open' | 'waiting' | 'resolved' | 'earlier'

export interface Group {
  name: GroupName
  rows: TicketSummary[]
  /** The state to read on to bring the group more rows; null when it has them all. */
  more: TicketState | null
}

/**
 * The rows read so far in the queue's groups, in the order of the list: a group for each state
 * asked for (`states`), also when it is empty, so that the queue says that nobody waits. Resolved
 * tickets are read the latest first: once one resolved more than 7 days before `now` is read, the
 * group of the last 7 days has all its rows.
 *
 * The tickets resolved earlier and the closed ones go in one group under the others, when the state
 * filter asks for them: closed ones by naming them, resolved ones by naming any states but those of
 * the list as it opens, which are no filter. The group is there once the resolved tickets are read
 * past the last 7 days, and shows the closed ones only once the resolved ones are read to their
 * end: a page more then always brings its rows in at the group's end, where it was asked for.
 */
export function groupRows(readings: Readings, states: readonly TicketState[], now: number): Group[] {
  const groups: Group[] = []
  for (const state of ['open', 'waiting'] as const) {
    const reading = readings[state]
    if (states.includes(state)) {
      groups.push({ name: state, rows: reading?.rows ?? [], more: reading?.next ? state : null })
    }
  }
  const resolved = states.includes('resolved') ? readings.resolved : undefined
  const lately = (row: TicketSummary) => now - Date.parse(row.turn_since) <= resolvedWithinMs
  const earlier = resolved?.rows.filter((row) => !lately(row)) ?? []
  if (states.includes('resolved')) {
    groups.push({
      name: 'resolved',
      rows: resolved?.rows.filter(lately) ?? [],
      more: resolved?.next && earlier.length === 0 ? 'resolved' : null,
    })
  }
  const asOpened = states.length === notClosed.length && notClosed.every((state) => states.includes(state))
  const resolvedToTheEnd = !resolved?.next
  if ((states.includes('closed') || (states.includes('resolved') && !asOpened))
    && (resolvedToTheEnd || earlier.length > 0)) {
    const closed = states.includes('closed') && resolvedToTheEnd ? readings.closed : undefined
    groups.push({
      name: 'earlier',
      rows: [...earlier, ...(closed?.rows ?? [])],
      more: !resolvedToTheEnd ? 'resolved' : closed?.next ? 'closed' : null,
    })
  }
  return groups
}

/**
 * The rows read with a page more: a ticket that comes again, as one whose turn started while the
 * queue was being read, takes the place the page gives it and leaves the one it had.
 */
export function withPage(rows: readonly TicketSummary[], page: readonly TicketSummary[]): TicketSummary[] {
  const again = new Set(page.map((row) => row.id))
  return [...rows.filter((row) => !again.has(row.id)), ...page]
}

/** The ticket open beside the queue, and the address of the list it was chosen for, if it was. */
export interface OpenTicket {
  ticket: number | null
  /** The list's address whose first row `ticket` was; null when no first row was chosen. */
  chosenFor: string | null
}

/**
 * The ticket to open beside the queue, given the one `held`. A ticket's own address says which
 * (`number`). The address of the list (`listHref`, `number` null) opens the first row of the first
 * group that has one (`first`; null for an empty queue, undefined until the queue answers): chosen
 * once for the list as the address asks for it, and kept whatever the queue reads since, so that a
 * refresh never moves the open ticket. Until the queue answers, the ticket open before stays; an
 * empty queue chooses nothing, and the first ticket to come is then the one to open. Coming back
 * from a ticket's address to the list's chooses anew. Gives `held` itself when nothing changes.
 */
export function chooseOpen(
  held: OpenTicket, number: number | null, listHref: string, first: number | null | undefined,
): OpenTicket {
  const next = number !== null ? { ticket: number, chosenFor: null }
    : first === undefined || held.chosenFor === listHref ? held
      : { ticket: first, chosenFor: first === null ? null : listHref }
  return next.ticket === held.ticket && next.chosenFor === held.chosenFor ? held : next
}

/** Where the open ticket counts as being in the queue, for the keys that go on from it. */
export interface Place {
  ticket: number
  group: GroupName
  /** Its row there, and those of the group before and after it, in order, each by `asItWas`. */
  row: string
  before: readonly string[]
  after: readonly string[]
}

/** The agreed date of a waiting ticket, once it has passed: those tickets come first in their group. */
const passedDate = (row: TicketSummary): string | null =>
  (row.agreed_date_reached === 'passed' ? row.agreed_date ?? null : null)

/** Whether both are on the same turn, with the same date passed if any: what says the place in the group. */
const samePlace = (a: TicketSummary, b: TicketSummary): boolean =>
  a.state === b.state && a.turn_since === b.turn_since && passedDate(a) === passedDate(b)

/** A row by its ticket and what says its place in the group. */
const asItWas = (row: TicketSummary) => `${row.number} ${row.state} ${row.turn_since} ${passedDate(row) ?? ''}`

/**
 * The place of `ticket` in the queue, given the one `held` until now. It follows the ticket's row
 * while the ticket is on the turn it had there. Once its turn is another, as when it is resolved, its
 * agreed date has passed or no longer has, or
 * its row left the queue, as when it is given to another agent, the place stays where the agent was
 * working, between the rows that were around it, also when that is undone: the row may be back at
 * the other end of its group, or past the rows read. Null for a ticket that never had a row.
 */
export function placeOf(groups: readonly Group[], ticket: number | null, held: Place | null): Place | null {
  const known = held?.ticket === ticket ? held : null
  for (const { name, rows } of groups) {
    const at = rows.findIndex((row) => row.number === ticket)
    if (at < 0) continue
    const row = asItWas(rows[at])
    if (known && known.row !== row) return known
    return {
      ticket: rows[at].number, group: name, row,
      before: rows.slice(0, at).map(asItWas), after: rows.slice(at + 1).map(asItWas),
    }
  }
  return known
}

/**
 * How many of `rows` are before `place`: up to the nearest row that was after it and is still where
 * it was, or, with none left, past the nearest that was before it.
 */
function rowsBefore(rows: readonly TicketSummary[], { before, after }: Place): number {
  const now = rows.map(asItWas)
  const next = after.find((row) => now.includes(row))
  return next !== undefined ? now.indexOf(next) : now.findLastIndex((row) => before.includes(row)) + 1
}

/**
 * Where the key for the next row (`by` 1) or the previous one (-1) goes from the open ticket, at its
 * `place` (placeOf): to the row to open, across the groups, or, at the end of a group with more rows
 * than are read, first to the state to read on, so that no ticket is gone over unseen. Null past the
 * ends. From a ticket that never had a row, down to the first.
 */
export function step(
  groups: readonly Group[], ticket: number | null, place: Place | null, by: 1 | -1,
): { open: TicketSummary } | { read: TicketState } | null {
  const others = groups.map(({ rows }) => rows.filter((row) => row.number !== ticket))
  const here = place ? groups.findIndex(({ name }) => name === place.group) : -1
  if (!place || here < 0) {
    const first = others.flat()[0]
    return by === 1 && first ? { open: first } : null
  }
  const at = rowsBefore(others[here], place)
  const before = [...others.slice(0, here).flat(), ...others[here].slice(0, at)]
  const after = others[here].slice(at)
  const { more } = groups[here]
  if (by === 1 && after.length === 0 && more) return { read: more }
  const to = by === 1 ? [...after, ...others.slice(here + 1).flat()][0] : before.at(-1)
  return to ? { open: to } : null
}

/** The tickets, by number, that `after` has in another group than `before`. */
export function changedGroup(before: readonly Group[], after: readonly Group[]): number[] {
  const was = new Map(before.flatMap(({ name, rows }) => rows.map((row) => [row.number, name] as const)))
  return after.flatMap(({ name, rows }) => rows.map((row) => row.number)
    .filter((number) => (was.get(number) ?? name) !== name))
}

/** Whose tickets the bench's switch picks, in its order: the agent's, nobody's, anyone's. */
export const switchChoices = ['me', 'none', ''] as const

/** Whether `assignee` is one the bench's switch picks. An agent's id comes only from an address. */
export const isOnSwitch = (assignee: string): boolean => (switchChoices as readonly string[]).includes(assignee)

/**
 * `filters` with none of the filter bar's in force. Whose tickets the switch shows is no filter of
 * the bar, and stays; another agent's, which only an address asks for, is, and goes.
 */
export function withoutBarFilters(filters: TicketFilters): TicketFilters {
  return { ...defaultFilters, assignee: isOnSwitch(filters.assignee) ? filters.assignee : '' }
}

/** One of the filter bar's filters, by the name of what it narrows. */
export type FilterName = keyof TicketFilters

/** A filter in force, and the filters left once it is removed. */
export interface FilterInForce {
  name: FilterName
  without: TicketFilters
}

/**
 * The filter bar's filters that narrow the queue, in the bar's order: the states, when they are not
 * those of the list as it opens, the tickets at risk alone, another agent's tickets, the asset, the
 * customer, its site, the topic and the words searched. Removing a customer removes its site too,
 * which is picked among the customer's.
 */
export function filtersInForce(filters: TicketFilters): FilterInForce[] {
  const none = withoutBarFilters(filters)
  const names = (['atRisk', 'assignee', 'asset', 'customer', 'site', 'topic', 'q'] as const)
    .filter((name) => filters[name] !== none[name])
  const states = ticketsHref({ ...none, states: filters.states }) !== ticketsHref(none)
  return [
    ...(states ? [{ name: 'states' as const, without: { ...filters, states: none.states } }] : []),
    ...names.map((name) => ({
      name,
      without: { ...filters, [name]: none[name], ...(name === 'customer' && { site: none.site }) },
    })),
  ]
}

/**
 * What the box that counts the tickets at risk asks for when it is pressed. They are counted among all
 * those the agent has access to, so it asks for exactly those: the filters in force give way, and so
 * does whose tickets the switch shows. Pressed again, it removes that filter alone, as its pill does.
 */
export function atRiskPressed(filters: TicketFilters): TicketFilters {
  return filters.atRisk ? { ...filters, atRisk: false } : { ...defaultFilters, atRisk: true }
}

/**
 * What a queue without a ticket says to do next, for each position of the switch: where else to
 * look, or, while a filter other than the state is in force, to remove one, and where the closed
 * tickets are when they are left out, unless the tickets at risk alone are asked for, which no closed
 * one is. The state alone is no filter to remove: with every state asked for there is nothing more to
 * see without it.
 */
export function emptyWords(filters: TicketFilters, t: I18n['t']): string {
  const unassigned = t('bench.unassigned')
  const everyones = t('bench.everyones')
  // Where the state of the closed tickets is picked.
  const past = { all: t('filters.allStates'), filters: t('bench.filters') }
  const whose = filters.assignee === 'me' ? 'mine' : filters.assignee === 'none' ? 'unassigned' : 'everyones'
  const inForce = filtersInForce(filters)
  if (inForce.some(({ name }) => name !== 'states')) {
    const words = {
      mine: () => t('bench.empty.mineFiltered', { everyones }),
      unassigned: () => t('bench.empty.unassignedFiltered', { everyones }),
      everyones: () => t('bench.empty.filtered'),
    }[whose]()
    return filters.states.includes('closed') || filters.atRisk ? words : `${words} ${t('bench.empty.closedToo', past)}`
  }
  if (inForce.length === 0) {
    return {
      mine: () => t('bench.empty.mine', { unassigned }),
      unassigned: () => t('bench.empty.unassigned', { everyones }),
      everyones: () => t('bench.empty.everyones', past),
    }[whose]()
  }
  if (filters.states.length < allStates.length) return t('bench.empty.state', { filters: past.filters })
  return {
    mine: () => t('bench.empty.mineAll', { unassigned }),
    unassigned: () => t('bench.empty.unassignedAll', { everyones }),
    everyones: () => t('bench.empty.everyonesAll'),
  }[whose]()
}

/**
 * What a group without a ticket says in a queue that has some: that none match while a filter other
 * than the state is in force, or whose there are none of on a position of the switch; else what
 * brings tickets there.
 */
export function emptyGroupWords(group: GroupName, filters: TicketFilters, t: I18n['t']): string {
  if (filtersInForce(filters).some(({ name }) => name !== 'states')) return t('bench.group.none.filtered')
  if (filters.assignee === 'me') return t('bench.group.none.mine')
  if (filters.assignee === 'none') return t('bench.group.none.unassigned')
  if (group === 'waiting') return t('bench.group.none.waiting', { state: t('state.waiting') })
  return t(`bench.group.none.${group}`)
}

/** What the queue and the open ticket's page both know of a ticket's turn. */
type Turn = Pick<TicketSummary, 'state' | 'turn_since'>

/**
 * How long a wait that began at `since` has lasted, in words: "less than 1 min", "12 min",
 * "2 h 10", "3 days", counting whole minutes up to an hour, hours and minutes up to a day, then
 * whole days. A wait that begins after `now`, by a clock running ahead, has just begun.
 */
export function waitWords(since: string, now: number, t: I18n['t']): string {
  const ms = now - Date.parse(since)
  if (ms < minute) return t('bench.wait.underMinute')
  if (ms < day) return hoursAndMinutes(ms, t)
  return t('bench.wait.days', { count: Math.floor(ms / day) })
}

/** A time of a minute or more, in short and in whole minutes: "20 min", "1 h 05", "30 h". */
export function hoursAndMinutes(ms: number, t: I18n['t']): string {
  if (ms < hour) return t('bench.wait.minutes', { minutes: Math.floor(ms / minute) })
  const hours = Math.floor(ms / hour)
  const minutes = Math.floor((ms % hour) / minute)
  return minutes === 0
    ? t('bench.wait.hours', { hours })
    : t('bench.wait.hoursMinutes', { hours, minutes: String(minutes).padStart(2, '0') })
}

/** Whether an open ticket has waited long enough to ask for attention: more than 2 hours. */
export const isLongWait = (ticket: Turn, now: number) =>
  ticket.state === 'open' && now - Date.parse(ticket.turn_since) > longWaitMs

/**
 * When something happened, in words, by the calendar of the agent's browser: today with its time
 * ("today, 14:05"), the day before ("yesterday"), else its date in short as the lists write it
 * ("8 Dec", "14/06/2025").
 */
export function whenWords(at: string, now: number, locale: Locale, t: I18n['t']): string {
  const on = dayOf(at, now)
  if (on === 'today') return t('bench.when.today', { time: timeOfDay(at, locale) })
  return on === 'yesterday' ? t('bench.when.yesterday') : shortTime(at, now, locale)
}

/**
 * The time of a ticket's turn: how long an open one has waited, when any other came to its state.
 * The row and the open ticket's band both say it through here, so that they never disagree.
 */
const turnTime = (ticket: Turn, now: number, locale: Locale, t: I18n['t']): string =>
  ticket.state === 'open' ? waitWords(ticket.turn_since, now, t) : whenWords(ticket.turn_since, now, locale, t)

/**
 * What a row says of its ticket's turn: an open ticket for how long it has waited ("for 2 h 10"), a
 * waiting one since when it waits ("since yesterday", "since 2 Dec"), a resolved or closed one when
 * it became so ("resolved 7 Dec"). The words of a language go before any day alike, so they need
 * no article that would change with the day's number.
 */
export function rowWhen(row: Turn, now: number, locale: Locale, t: I18n['t']): string {
  const time = turnTime(row, now, locale, t)
  if (row.state === 'open') return t('bench.row.for', { wait: time })
  if (row.state === 'waiting') return t('bench.row.since', { when: time })
  return t(row.state === 'resolved' ? 'bench.row.resolved' : 'bench.row.closed', { when: time })
}

const bandKeys = {
  open: 'bench.band.open', waiting: 'bench.band.waiting', resolved: 'bench.band.resolved', closed: 'bench.band.closed',
} as const

/**
 * What the band of the open ticket says of its turn: the message that says whose it is, and the
 * time to put in it, the one the ticket's row names.
 */
export const turnWords = (ticket: Turn, now: number, locale: Locale, t: I18n['t']) =>
  ({ key: bandKeys[ticket.state], time: turnTime(ticket, now, locale, t) })

/**
 * The rows read with the open ticket as its page has just read it, so that a change made there, or
 * a message come meanwhile, shows on its row before the queue is read again: in place while its
 * turn is the same and its agreed date has not come to pass, or no longer has, else where the order of the bench puts it in the group of its state. It leaves
 * the queue where that state is not asked for, and where its place is after the last row of a group
 * with more to read, as it would when read again. A problem of its assets, which only the list says,
 * stays as the row had it. A ticket the queue has no row for changes nothing: whether it belongs
 * there is the core's to say. Nor does one read before its row was, which the row is newer than: so
 * the same call puts the ticket back over an older answer that lands after it.
 */
export function withTicket(readings: Readings, ticket: TicketDetail): Readings {
  // States read apart can each have it, one from before a change and one from after.
  const rowsOfIt = Object.values(readings).flatMap((reading) => reading.rows).filter((row) => row.id === ticket.id)
  const changedAt = Date.parse(ticket.updated_at)
  if (rowsOfIt.length === 0 || rowsOfIt.some((row) => Date.parse(row.updated_at) > changedAt)) return readings
  const held = rowsOfIt[0]
  const row: TicketSummary = {
    ...held,
    title: ticket.title,
    state: ticket.state,
    waiting_reason: ticket.waiting_reason,
    agreed_date: ticket.agreed_date,
    agreed_date_reached: ticket.agreed_date_reached,
    priority: ticket.priority,
    topic: ticket.topic,
    customer_name: ticket.customer.name,
    requester_name: ticket.requester?.name ?? null,
    requester_email: ticket.requester?.email ?? null,
    requester_departed: ticket.requester?.departed ?? false,
    assignee_name: ticket.assignee?.name ?? null,
    sites: ticket.sites,
    sla: ticket.sla,
    deadlines: ticket.deadlines,
    turn_since: ticket.turn_since,
    updated_at: ticket.updated_at,
  }
  if (rowsOfIt.length === 1 && JSON.stringify(row) === JSON.stringify(held)) return readings
  const stays = rowsOfIt.length === 1 && samePlace(row, held)
  const after: Readings = {}
  for (const [state, { rows, next }] of Object.entries(readings) as [TicketState, Reading][]) {
    if (stays) {
      after[state] = { rows: rows.map((other) => (other === held ? row : other)), next }
      continue
    }
    const others = rows.filter((other) => other.id !== row.id)
    if (state === row.state) {
      const place = others.findIndex((other) => comesBefore(row, other))
      if (place >= 0) others.splice(place, 0, row)
      else if (next === null) others.push(row)
    }
    after[state] = { rows: others, next }
  }
  return after
}

/**
 * What the open tickets' pages read while the queue was being read, to put on the rows that reading
 * brings: it was asked before they were, and may have them as they no longer are.
 */
export function ticketsPut() {
  const put = new Map<string, TicketDetail>()
  return {
    /** The queue is asked for from now on: what was put before is in the answer already. */
    asked: () => put.clear(),
    /** A ticket's page was read. */
    put: (ticket: TicketDetail) => { put.set(ticket.id, ticket) },
    /** The rows of the queue's answer, with the tickets put since it was asked for. */
    on: (answer: Readings): Readings => [...put.values()].reduce(withTicket, answer),
  }
}

/** Whether `a` is before `b`, of the same state, in the order of the bench. */
function comesBefore(a: TicketSummary, b: TicketSummary): boolean {
  const [passed, other] = [passedDate(a), passedDate(b)]
  if (passed !== other) return passed !== null && (other === null || passed < other)
  const later = Date.parse(a.turn_since) - Date.parse(b.turn_since)
  if (later === 0) return a.number < b.number
  return a.state === 'open' || a.state === 'waiting' ? later < 0 : later > 0
}
