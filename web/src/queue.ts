// What the bench's queue says, apart from how it is drawn (Bench.tsx): the groups its rows go in,
// how a page of rows joins those already read, which ticket is open beside it, the count above its
// groups, the words for how long a ticket has waited, since when it waits and when it was resolved,
// in the agent's language, and which of its filters are in force.
import type { TicketState, TicketSummary } from './api/client'
import { shortTime } from './dates'
import { formattingLocale, type Locale } from './i18n/locale'
import type { I18n } from './i18n/translate'
import { defaultFilters, notClosed, ticketsHref, type TicketFilters } from './route'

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

/**
 * What the line above the groups counts, of the tickets the list gives for the queue's filters: how
 * many are not closed, and how many of those are unassigned (a closed ticket is no work left,
 * assigned or not).
 */
export function countsOf(tickets: readonly TicketSummary[]): { notClosed: number; unassigned: number } {
  const left = tickets.filter((ticket) => ticket.state !== 'closed')
  return { notClosed: left.length, unassigned: left.filter((ticket) => !ticket.assignee_name).length }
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

/**
 * How many of the filter bar's filters narrow the queue: the states, when they are not those of the
 * list as it opens, the customer, its site, the topic, the asset, the words searched and another
 * agent's tickets, each counted once.
 */
export function filtersInForceCount(filters: TicketFilters): number {
  const none = withoutBarFilters(filters)
  const states = ticketsHref({ ...none, states: filters.states }) !== ticketsHref(none)
  const others = (['assignee', 'customer', 'site', 'asset', 'topic', 'q'] as const)
    .filter((name) => filters[name] !== none[name])
  return (states ? 1 : 0) + others.length
}

/** Whether one of the filter bar's filters narrows the queue. */
export const filtersInForce = (filters: TicketFilters) => filtersInForceCount(filters) > 0

/**
 * How long a wait that began at `since` has lasted, in words: "less than 1 min", "12 min",
 * "2 h 10", "3 days", counting whole minutes up to an hour, hours and minutes up to a day, then
 * whole days. A wait that begins after `now`, by a clock running ahead, has just begun.
 */
export function waitWords(since: string, now: number, t: I18n['t']): string {
  const ms = now - Date.parse(since)
  if (ms < minute) return t('bench.wait.underMinute')
  if (ms < hour) return t('bench.wait.minutes', { minutes: Math.floor(ms / minute) })
  if (ms < day) {
    const hours = Math.floor(ms / hour)
    const minutes = Math.floor((ms % hour) / minute)
    return minutes === 0
      ? t('bench.wait.hours', { hours })
      : t('bench.wait.hoursMinutes', { hours, minutes: String(minutes).padStart(2, '0') })
  }
  return t('bench.wait.days', { count: Math.floor(ms / day) })
}

/** Whether a wait that began at `since` is long enough to ask for attention: more than 2 hours. */
export const isLongWait = (since: string, now: number) => now - Date.parse(since) > longWaitMs

/** Where the day of `at` falls by the calendar of the agent's browser, seen from `now`. */
function dayOf(at: string, now: number): 'today' | 'yesterday' | 'another' {
  const then = new Date(at)
  const today = new Date(now)
  const sameDay = (a: Date, b: Date) =>
    a.getFullYear() === b.getFullYear() && a.getMonth() === b.getMonth() && a.getDate() === b.getDate()
  if (sameDay(then, today)) return 'today'
  // The day before by the calendar, whatever the length of the day the clocks change on.
  const dayBefore = new Date(today.getFullYear(), today.getMonth(), today.getDate() - 1)
  return sameDay(then, dayBefore) ? 'yesterday' : 'another'
}

/**
 * When something happened, in words, by the calendar of the agent's browser: today with its time
 * ("today, 14:05"), the day before ("yesterday"), else its date in short as the lists write it
 * ("8 Dec", "14/06/2025").
 */
export function whenWords(at: string, now: number, locale: Locale, t: I18n['t']): string {
  const on = dayOf(at, now)
  if (on === 'today') {
    const time = new Intl.DateTimeFormat(formattingLocale(locale), { timeStyle: 'short' }).format(new Date(at))
    return t('bench.when.today', { time })
  }
  return on === 'yesterday' ? t('bench.when.yesterday') : shortTime(at, now, locale)
}

/**
 * What a row says of its ticket's turn: an open ticket for how long it has waited ("for 2 h 10"), a
 * waiting one since when it waits ("since yesterday", "since 2 Dec"), a resolved or closed one when
 * it became so ("resolved 7 Dec"). The words of a language go before any day alike, so they need
 * no article that would change with the day's number.
 */
export function rowWhen(row: TicketSummary, now: number, locale: Locale, t: I18n['t']): string {
  if (row.state === 'open') return t('bench.row.for', { wait: waitWords(row.turn_since, now, t) })
  const when = whenWords(row.turn_since, now, locale, t)
  if (row.state === 'waiting') return t('bench.row.since', { when })
  return t(row.state === 'resolved' ? 'bench.row.resolved' : 'bench.row.closed', { when })
}
