// How long tickets take, in words, as the statistics say it: durations in the hours counted, their
// change against the period before, the bands of their distributions and which hours those are.
import type {
  StatisticsHours, StatisticsLeftOut, StatisticsPartOfTime, StatisticsTicketsInBand, StatisticsTime, StatisticsTimeFigure,
} from './api/client'
import type { Slot } from './chart'
import type { I18n } from './i18n/translate'
import { hoursAndMinutes } from './queue'
import { closedDaysWords, coverageWords } from './slaWords'
import { percentWords } from './statisticsWords'

type Words = Pick<I18n, 't' | 'locale' | 'formatNumber'>

const MINUTE = 60
const HOUR = 60 * MINUTE

/** Under so many tickets a figure says how many it is of, as one of them can make it. */
const FEW = 5

/** A duration in hours, however long: "less than 1 min", "20 min", "1 h 05", and from 100 hours "2,111 h". */
export function hoursWords(seconds: number, { t, formatNumber }: Pick<Words, 't' | 'formatNumber'>): string {
  if (seconds < MINUTE) return t('bench.wait.underMinute')
  if (seconds < 100 * HOUR) return hoursAndMinutes(seconds * 1000, t)
  return t('bench.wait.hours', { hours: formatNumber(Math.round(seconds / HOUR)) })
}

/**
 * How long a ticket took: in hours, and from two days on in days, each worth `day` seconds of the
 * hours counted: "3.5 days". Where a day is not worth what the page says of them all, `usual`, its hours
 * are said too: "3.5 days of 24 h". Always in hours where a day is worth nothing, and a dash without a time.
 */
export function durationWords(
  seconds: number | null | undefined, day: number | null | undefined, words: Words, usual: number | null | undefined = day,
): string {
  if (seconds === null || seconds === undefined) return '–'
  if (!day || seconds < 2 * day) return hoursWords(seconds, words)
  const days = words.formatNumber(Math.round((seconds / day) * 10) / 10)
  return day === usual ? words.t('statistics.times.days', { days })
    : words.t('statistics.times.daysOf', { days, day: hoursWords(day, words) })
}

/** How many tickets of a period have no time that can be told. */
const leftOutOf = ({ left_out: { before_history, without_hours } }: Pick<StatisticsTimeFigure, 'left_out'>): number =>
  before_history + without_hours

/**
 * What is said in the place of a time of no ticket: `none`, that there is no such ticket, unless there
 * are some and their time cannot be told. Undefined for a time that there is.
 */
export function noTimeWords<None extends string>(
  figures: Pick<StatisticsTimeFigure, 'tickets' | 'left_out'>[], none: None, { t }: Pick<Words, 't'>,
): string | undefined {
  if (figures.some(({ tickets }) => tickets > 0)) return undefined
  return figures.some((figure) => leftOutOf(figure) > 0) ? t('statistics.times.noneCounted') : none
}

/** Which tickets of the period are in none of its times, a sentence for each reason there is. */
export function leftOutWords(
  first: Pick<StatisticsTimeFigure, 'left_out'>, solution: Pick<StatisticsTimeFigure, 'left_out'>, { t, formatNumber }: Words,
): string[] {
  return (['before_history', 'without_hours'] as const).flatMap((why) => {
    const [responses, solutions] = [first.left_out[why], solution.left_out[why]]
    if (responses + solutions === 0) return []
    const counts = { first: formatNumber(responses), solution: formatNumber(solutions) }
    return [t(why === 'before_history' ? 'statistics.times.leftOutHistory' : 'statistics.times.leftOutHours', counts)]
  })
}

/** The same of the solutions alone, where no other time is told. */
export function solutionsLeftOutWords(leftOut: StatisticsLeftOut, { t, formatNumber }: Words): string[] {
  return (['before_history', 'without_hours'] as const).flatMap((why) => {
    if (leftOut[why] === 0) return []
    const counts = { solution: formatNumber(leftOut[why]) }
    return [t(why === 'before_history' ? 'statistics.customers.leftOutHistory' : 'statistics.customers.leftOutHours', counts)]
  })
}

/** The figures a time is told by: the one in the middle, and the one nine tickets in ten stay within. */
export type Told = 'median_seconds' | 'nine_in_ten_seconds'

/** That a time is of a few tickets only, and how many; undefined when they are not few, or none. */
export const fewWords = ({ tickets }: Pick<StatisticsTime, 'tickets'>, { t }: Pick<Words, 't'>): string | undefined =>
  tickets > 0 && tickets < FEW ? t('statistics.times.few', { count: tickets }) : undefined

/**
 * How a time changed against the period before: an arrow, if it did, and the words that say it, with
 * how many tickets that one was of when they were few. Two that read the same are the same. `usual` is
 * what a day is worth on the page.
 */
export function timeChangeWords(
  figure: StatisticsTimeFigure, told: Told, usual: number | null | undefined, words: Words,
): { arrow: '▲' | '▼' | null; words: string } {
  const { t } = words
  const { before } = figure
  if (!before) return { arrow: null, words: t('statistics.change.unknown') }
  const [now, then] = [figure[told] ?? null, before[told] ?? null]
  if (then === null) {
    if (leftOutOf(before) > 0) return { arrow: null, words: t('statistics.times.noneCountedBefore') }
    return { arrow: null, words: t(now === null ? 'statistics.change.stillNoneFeminine' : 'statistics.change.fromNoneFeminine') }
  }
  const time = durationWords(then, before.day_seconds, words, usual)
  const than = before.tickets < FEW ? t('statistics.times.ofFew', { time, count: before.tickets }) : time
  if (now === null) return { arrow: null, words: t('statistics.sla.change.before', { before: than }) }
  if (durationWords(now, figure.day_seconds, words, usual) === time) return { arrow: null, words: t('statistics.change.same', { before: than }) }
  return now > then
    ? { arrow: '▲', words: t('statistics.times.longer', { before: than }) }
    : { arrow: '▼', words: t('statistics.times.shorter', { before: than }) }
}

/** A band of a distribution: "≤ 15 min", "1–4 h", "> 8 h", and in full "Over 1 h, up to 4 h". */
export function bandSlot({ from_seconds: from, to_seconds }: Omit<StatisticsTicketsInBand, 'tickets'>, words: Words): Slot {
  const { t } = words
  const to = to_seconds ?? null
  const time = (seconds: number) => hoursWords(seconds, words)
  // Both ends in one unit, which is said once: hours where they are whole ones.
  const inHours = from % HOUR === 0 && (to === null || to % HOUR === 0)
  const short = (seconds: number) => String(seconds / (inHours ? HOUR : MINUTE))
  const unit = t(inHours ? 'statistics.times.band.hours' : 'statistics.times.band.minutes')
  const named = (range: string, name: string): Slot =>
    ({ label: t('statistics.times.band.short', { range, unit }), stacked: [range, unit], name })
  if (to === null) return named(t('statistics.times.band.overShort', { from: short(from) }), t('statistics.times.band.over', { from: time(from) }))
  if (from === 0) return named(t('statistics.times.band.upToShort', { to: short(to) }), t('statistics.times.band.upTo', { to: time(to) }))
  return named(
    t('statistics.times.band.betweenShort', { from: short(from), to: short(to) }),
    t('statistics.times.band.between', { from: time(from), to: time(to) }),
  )
}

/** A part of the time to the solution: "51% (8 h 30)". */
export const partWords = ({ seconds, percent }: StatisticsPartOfTime, words: Words): string =>
  words.t('statistics.times.part', {
    percent: percentWords({ met: seconds, percent }, words),
    time: seconds === 0 ? words.t('bench.wait.hours', { hours: words.formatNumber(0) }) : hoursWords(seconds, words),
  })

/** Which hours the times count, and what a day is worth in them. */
export function countedHoursWords({ counted, default_sla: sla, day_seconds: day }: StatisticsHours, words: Words): string {
  const { t } = words
  if (!sla) return t('statistics.hours.noSla', { day: day ? hoursWords(day, words) : '–' })
  if (counted === 'clock') return `${clockWords(day, words)} ${t('statistics.hours.clockDeadlines')}`
  const said = { name: sla.name, hours: coverageWords(sla.content, words), closed: closedDaysWords(sla.content, words) }
  return slaHoursWords(t('statistics.hours.slaDefault', said), day, words)
}

type Day = StatisticsHours['day_seconds']

/** That the times count by the clock. */
export const clockWords = (day: Day, words: Words): string =>
  words.t('statistics.hours.clockLine', { day: day ? hoursWords(day, words) : '–' })

/** That the times count in the hours of the SLAs; `usual`: what is told of the default one's, if anything. */
export function slaHoursWords(usual: string | null, day: Day, words: Words): string {
  const { t } = words
  const worth = day ? t('statistics.hours.slaDay', { day: hoursWords(day, words) }) : t('statistics.hours.slaNoDay')
  return [t('statistics.hours.slaLine'), usual, worth].filter(Boolean).join(' ')
}
