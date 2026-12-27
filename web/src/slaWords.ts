// What an SLA says, in words for agents: its coverage, its closed days and its times by priority;
// and which SLA a customer has.
import type { CustomerSla, DayOfCoverage, Priority, SlaContent, SlaPriorityTimes, SlaTime } from './api/client'
import { formattingLocale, type Locale } from './i18n/locale'
import type { I18n } from './i18n/translate'

// The API's description lets a request leave out what the core then takes as nothing; it answers
// with all of it.
export const timesOf = ({ times }: SlaContent, priority: Priority) => times?.[priority] ?? {}

type Words = Pick<I18n, 't' | 'locale'>

/** The days of the week as the core names them, from Monday. */
export const week = ['monday', 'tuesday', 'wednesday', 'thursday', 'friday', 'saturday', 'sunday'] as const
/** The most urgent first, as it is the one asked about first. */
export const priorities: readonly Priority[] = ['urgent', 'high', 'normal', 'low']

/** The name of a day of the week, by its place from Monday. */
export const dayName = (day: number, locale: Locale, weekday: 'long' | 'short' = 'long') =>
  // 1 January 2024 was a Monday.
  new Intl.DateTimeFormat(locale, { weekday, timeZone: 'UTC' }).format(Date.UTC(2024, 0, 1 + day))

const listed = (words: string[], locale: Locale) => new Intl.ListFormat(locale).format(words)

/** Days of the week by their places, in order: "Monday to Friday", "Monday and Tuesday", "every day". */
function daysWords(days: number[], { t, locale }: Words): string {
  if (days.length === week.length) return t('sla.everyDay')
  const words: string[] = []
  for (let first = 0; first < days.length;) {
    let last = first
    while (days[last + 1] === days[last] + 1) last++
    // Two days are as short by their names as from one to the other.
    if (last - first >= 2) {
      words.push(t('sla.dayToDay', { from: dayName(days[first], locale), to: dayName(days[last], locale) }))
    } else {
      words.push(...days.slice(first, last + 1).map((day) => dayName(day, locale)))
    }
    first = last + 1
  }
  return listed(words, locale)
}

function hoursWords(days: string, { opens, closes }: DayOfCoverage, { t }: Words): string {
  // 00:00 closes a day at its end.
  if (closes !== '00:00') return t('sla.hours', { days, opens, closes })
  return opens === '00:00' ? t('sla.wholeDay', { days }) : t('sla.hoursToMidnight', { days, opens })
}

/** The hours of a coverage, the days that have the same ones said together; none without any. */
function hoursOfCoverage(content: SlaContent, words: Words): string[] {
  // By hours, in the order of the first day that has them.
  const byHours = new Map<string, { hours: DayOfCoverage; days: number[] }>()
  for (const [place, name] of week.entries()) {
    const hours = content.coverage.find((c) => c.day === name)
    if (!hours) continue
    const key = `${hours.opens}-${hours.closes}`
    const same = byHours.get(key)
    if (same) same.days.push(place)
    else byHours.set(key, { hours, days: [place] })
  }
  return [...byHours.values()].map(({ hours, days }) => hoursWords(daysWords(days, words), hours, words))
}

/** When what has no priority counts, as the inbox time limit does: the hours alone. */
export function coverageHoursWords(content: SlaContent, words: Words): string {
  return hoursOfCoverage(content, words).join('; ') || words.t('sla.noHours')
}

/** When the times count: the hours, and the priorities that count at all hours instead. */
export function coverageWords(content: SlaContent, words: Words): string {
  const { t, locale } = words
  const said = hoursOfCoverage(content, words)
  const atAllHours = priorities.filter((p) => {
    const { at_all_hours, first_response, solution } = timesOf(content, p)
    return at_all_hours && (first_response || solution)
  })
  if (atAllHours.length) {
    said.push(t('sla.atAllHours', { priorities: listed(atAllHours.map((p) => t(`priority.${p}`)), locale) }))
  }
  return said.length ? said.join('; ') : t('sla.noHours')
}

/** Which days are closed; those listed by hand are counted, and listed by `closedDates`. */
export function closedDaysWords({ national_holidays_closed: holidays, closed_days: others = [] }: SlaContent, { t }: Words): string {
  if (!others.length) return t(holidays ? 'sla.closed.holidays' : 'sla.closed.none')
  return t(holidays ? 'sla.closed.holidaysAndOthers' : 'sla.closed.others', { count: others.length })
}

/**
 * How a day, given as `2026-11-27`, is written: "27 Nov 2026". A date without a time is read as
 * midnight UTC, and so written by the same clock: the browser's own would write the day before, west
 * of Greenwich.
 */
export const dayFormat = (locale: Locale) =>
  new Intl.DateTimeFormat(formattingLocale(locale), { dateStyle: 'medium', timeZone: 'UTC' })

/** The closed days listed by hand, as dates. */
export function closedDates({ closed_days: days = [] }: SlaContent, locale: Locale): string {
  const format = dayFormat(locale)
  return days.map((day) => format.format(new Date(day))).join(', ')
}

export const timeWords = ({ amount, unit }: SlaTime, { t }: Words) => t(`sla.time.${unit}`, { count: amount })

/** The times of one priority: "first response in 1 hour, solution in 8 hours". */
export function priorityTimesWords({ first_response: first, solution }: SlaPriorityTimes, words: Words): string {
  const { t } = words
  if (first && solution) return t('sla.times.both', { first: timeWords(first, words), solution: timeWords(solution, words) })
  if (first) return t('sla.times.firstOnly', { first: timeWords(first, words) })
  return solution ? t('sla.times.solutionOnly', { solution: timeWords(solution, words) }) : t('sla.times.none')
}

/** The times of each priority, the most urgent first. */
export const timesWords = (content: SlaContent, words: Words): { priority: Priority; words: string }[] =>
  priorities.map((priority) => ({ priority, words: priorityTimesWords(timesOf(content, priority), words) }))

/**
 * Which SLA a customer has, as a list of customers says it. That it is retired is said beside it,
 * with a tag.
 */
export function customerSlaWords({ choice, name }: Pick<CustomerSla, 'choice' | 'name'>, t: I18n['t']): string {
  if (choice === 'none') return t('customer.slaNone')
  if (name == null) return t('customer.slaDefaultNoneYet')
  return choice === 'default' ? t('customer.slaDefault', { name }) : name
}
