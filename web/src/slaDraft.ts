// The rules of the SLA editor (SlaEditor.tsx): an SLA as its form holds it, what of it the form asks
// to put right before it is sent, what a working day of it is worth, and what becomes of the edits
// when another agent changes the SLA meanwhile. What can be counted is the core's to say: here is only
// what the form cannot send, and the length of the days as the core counts it (working_time.rs).
import type { DayOfCoverage, Priority, SlaContent, SlaTime } from './api/client'
import { priorities, timesOf, week } from './slaWords'

export type Weekday = (typeof week)[number]
export type Hours = Pick<DayOfCoverage, 'opens' | 'closes'>
export type TimeUnit = SlaTime['unit']
/** Written as the set of them all, so that one the core adds fails type-checking here until it is listed. */
export const timeUnits = Object.keys({ minutes: true, hours: true, working_days: true } satisfies Record<TimeUnit, true>) as TimeUnit[]

/** The two times of a priority, as the core names them. */
export const timeKinds = ['first_response', 'solution'] as const
export type TimeKind = (typeof timeKinds)[number]

/** A time as its fields hold it: the number as typed, '' for no deadline. */
export interface TimeDraft {
  amount: string
  unit: TimeUnit
}
export type PriorityDraft = Record<TimeKind, TimeDraft> & { at_all_hours: boolean }

/** What an SLA says, as the form holds it. Hours not typed yet are ''. */
export interface SlaDraft {
  /** The days with coverage. */
  days: readonly Weekday[]
  /** The hours of all of them but those with their own. */
  hours: Hours
  /** The days that differ. One without coverage keeps its hours, for when it has coverage again. */
  own: Partial<Record<Weekday, Hours>>
  nationalHolidaysClosed: boolean
  /** The other closed days, `2027-06-29`, in order. */
  closedDays: readonly string[]
  times: Record<Priority, PriorityDraft>
}

/** The part of the form a sentence is about; `coverage` is the days and the hours they share. */
export type Field = 'name' | 'coverage' | `coverage.${Weekday}` | 'closed_days' | `times.${Priority}.${TimeKind}`

/** The sentence that says what to put right. */
export type ToPutRight =
  'error.slaNameMissing' | 'slaEditor.hoursMissing' | 'error.dayClosesBeforeItOpens' | 'error.slaTimeUnderOne' | 'error.slaTimeTooFar'

const noTime: TimeDraft = { amount: '', unit: 'hours' }
const forEach = <Name extends string, T>(names: readonly Name[], of: (name: Name) => T) =>
  Object.fromEntries(names.map((name) => [name, of(name)])) as Record<Name, T>

/** What an SLA made from nothing starts from. */
export const emptyContent: SlaContent = { coverage: [], national_holidays_closed: false }

const weekdays = week.slice(0, 5)
const time = (amount: number, unit: TimeUnit): SlaTime => ({ amount, unit })

/** What the first SLA is proposed with: example values, to be made those of the help desk's agreements. */
export const firstContent: SlaContent = {
  coverage: weekdays.map((day) => ({ day, opens: '08:30', closes: '18:00' })),
  national_holidays_closed: true,
  closed_days: [],
  times: {
    urgent: { first_response: time(30, 'minutes'), solution: time(4, 'hours'), at_all_hours: false },
    high: { first_response: time(1, 'hours'), solution: time(8, 'hours'), at_all_hours: false },
    normal: { first_response: time(4, 'hours'), solution: time(3, 'working_days'), at_all_hours: false },
    low: { first_response: time(1, 'working_days'), solution: time(5, 'working_days'), at_all_hours: false },
  },
}

const sameHours = (a: Hours, b: Hours) => a.opens === b.opens && a.closes === b.closes

/** An SLA in the form: the hours that most days have are those they share, and the other days differ. */
export function draftOf(content: SlaContent): SlaDraft {
  const { coverage, national_holidays_closed: nationalHolidaysClosed, closed_days: closedDays = [] } = content
  const having = (hours: Hours) => coverage.filter((day) => sameHours(day, hours)).length
  const shared = coverage.reduce<DayOfCoverage | null>(
    (most, day) => (most && having(most) >= having(day) ? most : day), null)
  const typed = (given: SlaTime | null | undefined): TimeDraft =>
    given ? { amount: String(given.amount), unit: given.unit } : noTime
  return {
    days: week.filter((day) => coverage.some((c) => c.day === day)),
    hours: shared ? { opens: shared.opens, closes: shared.closes } : { opens: '', closes: '' },
    own: Object.fromEntries(coverage
      .filter((day) => shared && !sameHours(day, shared))
      .map(({ day, opens, closes }) => [day, { opens, closes }])),
    nationalHolidaysClosed,
    closedDays,
    times: forEach(priorities, (priority) => {
      const given = timesOf(content, priority)
      return {
        first_response: typed(given.first_response),
        solution: typed(given.solution),
        at_all_hours: given.at_all_hours ?? false,
      }
    }),
  }
}

/** The days with coverage, each with its hours, from Monday. */
export const coverageOf = ({ days, hours, own }: SlaDraft): DayOfCoverage[] =>
  week.filter((day) => days.includes(day)).map((day) => ({ day, ...(own[day] ?? hours) }))

/** What the draft says, for the core; only once nothing is to put right (`problemsOf`). */
export function contentOf(draft: SlaDraft): SlaContent {
  const sent = ({ amount, unit }: TimeDraft): SlaTime | null =>
    amount.trim() === '' ? null : { amount: Number(amount), unit }
  return {
    coverage: coverageOf(draft),
    national_holidays_closed: draft.nationalHolidaysClosed,
    closed_days: [...draft.closedDays],
    times: forEach(priorities, (priority) => {
      const { first_response: first, solution, at_all_hours } = draft.times[priority]
      return { first_response: sent(first), solution: sent(solution), at_all_hours }
    }),
  }
}

/** Whether two drafts say the same, however each is laid out: a day put back to the shared hours no longer differs. */
export function saysTheSame(a: SlaDraft, b: SlaDraft): boolean {
  // Numbers that cannot be sent count as they are typed.
  const said = (draft: SlaDraft) => JSON.stringify([
    contentOf(draft),
    priorities.map((p) => timeKinds.map((kind) => (isAmount(draft.times[p][kind].amount) ? '' : draft.times[p][kind].amount.trim()))),
  ])
  return said(a) === said(b)
}

/** The largest number the core reads: a greater one it could not say anything of. */
const largest = 2_147_483_647
const isAmount = (typed: string) => /^\d+$/.test(typed.trim())

/** What to put right before the core can read the draft, each a sentence for its part of the form. */
export function problemsOf(name: string, draft: SlaDraft): Partial<Record<Field, ToPutRight>> {
  const problems: Partial<Record<Field, ToPutRight>> = {}
  if (!name.trim()) problems.name = 'error.slaNameMissing'
  for (const { day, opens, closes } of coverageOf(draft)) {
    const problem = !opens || !closes ? 'slaEditor.hoursMissing'
      : minutesOf({ opens, closes }) === null ? 'error.dayClosesBeforeItOpens' : null
    if (problem) problems[draft.own[day] ? `coverage.${day}` as const : 'coverage'] = problem
  }
  for (const priority of priorities) {
    for (const kind of timeKinds) {
      const { amount } = draft.times[priority][kind]
      if (amount.trim() === '') continue
      if (!isAmount(amount) || Number(amount) < 1) problems[`times.${priority}.${kind}`] = 'error.slaTimeUnderOne'
      else if (Number(amount) > largest) problems[`times.${priority}.${kind}`] = 'error.slaTimeTooFar'
    }
  }
  return problems
}

/** Where the form says a refusal, given the part of the SLA the core says it is about; null for none of its own. */
export function placeOf(field: string | null, { own }: SlaDraft): Field | null {
  if (field === 'name' || field === 'closed_days') return field
  const [part, of, kind] = field?.split('.') ?? []
  if (part === 'coverage') {
    const day = week.find((d) => d === of)
    return day && own[day] ? `coverage.${day}` : 'coverage'
  }
  const priority = priorities.find((p) => p === of)
  const which = timeKinds.find((k) => k === kind)
  return part === 'times' && priority && which ? `times.${priority}.${which}` : null
}

/** How long a day's hours are, in minutes; null for hours that are missing or do not close after they open. */
function minutesOf({ opens, closes }: Hours): number | null {
  const sinceMidnight = (written: string) => {
    const [hour, minute] = written.split(':').map(Number)
    return hour * 60 + minute
  }
  if (!opens || !closes) return null
  // 00:00 closes a day at its end.
  const length = (sinceMidnight(closes) || 24 * 60) - sinceMidnight(opens)
  return length > 0 ? length : null
}

/**
 * What a working day is worth, the hours of the longest day of the coverage, and how much coverage a
 * week without closed days has, both in minutes; null while no day has hours, or some are not right.
 */
export function worthOf(coverage: readonly DayOfCoverage[]): { day: number; week: number } | null {
  const days = coverage.map(minutesOf)
  if (days.length === 0 || days.some((day) => day === null)) return null
  const minutes = days.map((day) => day ?? 0)
  return { day: Math.max(...minutes), week: minutes.reduce((sum, day) => sum + day, 0) }
}

/** A version of an SLA, or what one to make starts from. */
export interface Base {
  id: string
  content: SlaContent
}

/** The agent's edits, and what they were started on. */
export interface Edits {
  draft: SlaDraft
  from: Base
}

/**
 * What the form shows of an SLA as it reads now, given the agent's edits, if any: whether there is
 * something to save, and whether another agent changed it since the edits were started, whose version
 * saving would replace. Edits that come to nothing give way to the other agent's.
 */
export function followSla(edits: Edits | null, now: Base): { draft: SlaDraft; changed: boolean; overtaken: boolean } {
  const latest = draftOf(now.content)
  if (!edits) return { draft: latest, changed: false, overtaken: false }
  const changed = !saysTheSame(edits.draft, latest)
  if (edits.from.id === now.id) return { draft: edits.draft, changed, overtaken: false }
  if (!changed || saysTheSame(edits.draft, draftOf(edits.from.content))) return { draft: latest, changed: false, overtaken: false }
  return { draft: edits.draft, changed: true, overtaken: true }
}

/** The closed days with one more, in order; null when it is among them already. */
export const withClosedDay = (days: readonly string[], day: string): string[] | null =>
  days.includes(day) ? null : [...days, day].sort()

/** What was saved here and a list read before does not say yet, and what it took the place of. */
export interface Saved<T> {
  now: T
  /** The names, or the ids of the versions, of what it replaced, also by saves the list has not caught up with. */
  over: readonly string[]
}

/** `now`, known as `key`, saved over `replaced`, after `before` if the list had not caught up with it. */
export const savedOver = <T>(before: Saved<T> | null, replaced: string, key: string, now: T): Saved<T> =>
  ({ now, over: [...(before?.over ?? []), replaced].filter((other) => other !== key) })

/** Whether the list still says what was replaced; anything else is what was saved, or came after it. */
export const isBehind = (saved: Saved<unknown>, given: string): boolean => saved.over.includes(given)
