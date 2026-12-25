// What the bench's queue says, apart from how it is drawn (Bench.tsx): the groups its rows go in,
// how a page of rows joins those already read, the words for how long a ticket has waited and for
// when it was resolved, in the agent's language, and which of its filters are in force.
import type { TicketState, TicketSummary } from './api/client'
import { shortTime } from './dates'
import { formattingLocale, type Locale } from './i18n/locale'
import type { I18n } from './i18n/translate'
import { defaultFilters, ticketsHref, type TicketFilters } from './route'

const minute = 60_000
const hour = 60 * minute
const day = 24 * hour

/** How long ago a ticket was resolved at most for the queue to show it among the resolved ones. */
export const resolvedWithinMs = 7 * day
/** The wait past which an open ticket's row says it in the colour of what asks for attention. */
const lateAfterMs = 2 * hour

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
 * resolved in the last 7 days; and, only when the state filter asks for closed tickets, the closed
 * ones with those resolved earlier.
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
 * group of the last 7 days has all its rows. The earlier ones show under the closed tickets' group
 * when closed tickets are asked for, and nowhere otherwise; that group reads on through the
 * resolved tickets before the closed ones.
 */
export function groupRows(readings: Readings, states: readonly TicketState[], now: number): Group[] {
  const groups: Group[] = []
  for (const state of ['open', 'waiting'] as const) {
    const reading = readings[state]
    if (states.includes(state)) {
      groups.push({ name: state, rows: reading?.rows ?? [], more: reading?.next ? state : null })
    }
  }
  const resolved = readings.resolved
  const lately = (row: TicketSummary) => now - Date.parse(row.turn_since) <= resolvedWithinMs
  const earlier = resolved?.rows.filter((row) => !lately(row)) ?? []
  if (states.includes('resolved')) {
    groups.push({
      name: 'resolved',
      rows: resolved?.rows.filter(lately) ?? [],
      more: resolved?.next && earlier.length === 0 ? 'resolved' : null,
    })
  }
  if (states.includes('closed')) {
    const closed = readings.closed
    groups.push({
      name: 'earlier',
      rows: [...(states.includes('resolved') ? earlier : []), ...(closed?.rows ?? [])],
      more: states.includes('resolved') && resolved?.next && earlier.length > 0 ? 'resolved'
        : closed?.next ? 'closed' : null,
    })
  }
  return groups
}

/**
 * The rows read with a page more: a ticket that comes again, as one whose turn started while the
 * queue was being read, takes the place the page gives it and leaves the one it had.
 */
export function withPage(rows: readonly TicketSummary[], page: readonly TicketSummary[]): TicketSummary[] {
  const again = new Set(page.map((row) => row.number))
  return [...rows.filter((row) => !again.has(row.number)), ...page]
}

/** Whether the bench's switch picks this assignee: anyone, the agent, nobody. An agent's id comes only from an address. */
export const bySwitch = (assignee: string) => ['', 'me', 'none'].includes(assignee)

/**
 * `filters` with none of the filter bar's in force. Whose tickets the switch shows is no filter of
 * the bar, and stays; another agent's, which only an address asks for, is, and goes.
 */
export function withoutBarFilters(filters: TicketFilters): TicketFilters {
  return { ...defaultFilters, assignee: bySwitch(filters.assignee) ? filters.assignee : '' }
}

/** Whether one of the filter bar's filters narrows the queue. */
export const filtersInForce = (filters: TicketFilters) =>
  ticketsHref(filters) !== ticketsHref(withoutBarFilters(filters))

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
export const isLongWait = (since: string, now: number) => now - Date.parse(since) > lateAfterMs

/**
 * When something happened, in words, by the calendar of the agent's browser: today with its time
 * ("today, 14:05"), the day before ("yesterday"), else its date in short as the lists write it
 * ("8 Dec", "14/06/2025").
 */
export function whenWords(at: string, now: number, locale: Locale, t: I18n['t']): string {
  const then = new Date(at)
  const today = new Date(now)
  const sameDay = (a: Date, b: Date) =>
    a.getFullYear() === b.getFullYear() && a.getMonth() === b.getMonth() && a.getDate() === b.getDate()
  if (sameDay(then, today)) {
    const time = new Intl.DateTimeFormat(formattingLocale(locale), { timeStyle: 'short' }).format(then)
    return t('bench.when.today', { time })
  }
  // The day before by the calendar, whatever the length of the day the clocks change on.
  const dayBefore = new Date(today.getFullYear(), today.getMonth(), today.getDate() - 1)
  if (sameDay(then, dayBefore)) return t('bench.when.yesterday')
  return shortTime(at, now, locale)
}
