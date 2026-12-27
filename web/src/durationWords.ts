// How long tickets take, in words, as the statistics say it: durations in the hours counted, their
// change against the period before, the bands of their distributions and which hours those are.
import type { StatisticsHours, StatisticsPartOfTime, StatisticsTicketsInBand, StatisticsTime, StatisticsTimeFigure } from './api/client'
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
 * hours counted: "3.5 days". Always in hours where a day is worth nothing, and a dash without a time.
 */
export function durationWords(seconds: number | null | undefined, day: number | null | undefined, words: Words): string {
  if (seconds === null || seconds === undefined) return '–'
  if (!day || seconds < 2 * day) return hoursWords(seconds, words)
  return words.t('statistics.times.days', { days: words.formatNumber(Math.round((seconds / day) * 10) / 10) })
}

/** The figures a time is told by: the one in the middle, and the one nine tickets in ten stay within. */
export type Told = 'median_seconds' | 'nine_in_ten_seconds'

/** That a time is of a few tickets only, and how many; undefined when they are not few, or none. */
export const fewWords = ({ tickets }: Pick<StatisticsTime, 'tickets'>, { t }: Pick<Words, 't'>): string | undefined =>
  tickets > 0 && tickets < FEW ? t('statistics.times.few', { count: tickets }) : undefined

/**
 * How a time changed against the period before: an arrow, if it did, and the words that say it, with
 * how many tickets that one was of when they were few. Two that read the same are the same.
 */
export function timeChangeWords(
  figure: StatisticsTimeFigure, told: Told, day: number | null | undefined, words: Words,
): { arrow: '▲' | '▼' | null; words: string } {
  const { t } = words
  const { before } = figure
  if (!before) return { arrow: null, words: t('statistics.change.unknown') }
  const [now, then] = [figure[told] ?? null, before[told] ?? null]
  if (then === null) return { arrow: null, words: t('statistics.change.fromNoneFeminine') }
  const time = durationWords(then, day, words)
  const than = before.tickets < FEW ? t('statistics.times.ofFew', { time, count: before.tickets }) : time
  if (now === null) return { arrow: null, words: t('statistics.sla.change.before', { before: than }) }
  if (durationWords(now, day, words) === time) return { arrow: null, words: t('statistics.change.same', { before: than }) }
  return now > then
    ? { arrow: '▲', words: t('statistics.times.longer', { before: than }) }
    : { arrow: '▼', words: t('statistics.times.shorter', { before: than }) }
}

/** A band of a distribution: "≤ 15 min", "1–4 h", "> 8 h", and in full "Over 1 h, up to 4 h". */
export function bandSlot({ from_seconds: from, to_seconds: to }: Omit<StatisticsTicketsInBand, 'tickets'>, words: Words): Slot {
  const { t } = words
  const time = (seconds: number) => hoursWords(seconds, words)
  if (to === null || to === undefined) return { label: `> ${time(from)}`, name: t('statistics.times.band.over', { from: time(from) }) }
  if (from === 0) return { label: `≤ ${time(to)}`, name: t('statistics.times.band.upTo', { to: time(to) }) }
  // Both ends in the unit of the longer one, which is said once.
  const [unit, size] = to > HOUR ? ['bench.wait.hours', HOUR] as const : ['bench.wait.minutes', MINUTE] as const
  const range = `${from / size}–${to / size}`
  return {
    label: unit === 'bench.wait.hours' ? t(unit, { hours: range }) : t(unit, { minutes: range }),
    name: t('statistics.times.band.between', { from: time(from), to: time(to) }),
  }
}

/** A part of the time to the solution: "51% (8 h 30)". */
export const partWords = ({ seconds, percent }: StatisticsPartOfTime, words: Words): string =>
  words.t('statistics.times.part', {
    percent: percentWords({ met: seconds, percent }, words), time: seconds === 0 ? '0 h' : hoursWords(seconds, words),
  })

/** Which hours the times count, and what a day is worth in them. */
export function countedHoursWords({ counted, default_sla: sla, day_seconds: day }: StatisticsHours, words: Words): string {
  const { t } = words
  const worth = day ? hoursWords(day, words) : null
  if (!sla) return t('statistics.hours.noSla', { day: worth ?? '–' })
  if (counted === 'clock') return t('statistics.hours.clockLine', { day: worth ?? '–' })
  const said = { name: sla.name, hours: coverageWords(sla.content, words), closed: closedDaysWords(sla.content, words) }
  return worth ? t('statistics.hours.slaLine', { ...said, day: worth }) : t('statistics.hours.slaNoDay', said)
}
