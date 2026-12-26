// What the statistics page says in words: its period, the filters in force, how a figure changed
// against the period before, and why a period cannot be asked for.
import type { StatisticsFigure } from './api/client'
import { formattingLocale, type Locale } from './i18n/locale'
import type { I18n } from './i18n/translate'
import type { StatisticsFilters } from './route'

// A day without a time is read as midnight UTC, and so written by the same clock: the browser's own
// would write the day before, west of Greenwich.
const dayFormat = (locale: Locale) =>
  new Intl.DateTimeFormat(formattingLocale(locale), { dateStyle: 'medium', timeZone: 'UTC' })

/** A day, given as `2026-11-27`: "27 Nov 2026". */
export const dayWords = (day: string, locale: Locale) => dayFormat(locale).format(new Date(day))

/** A period from a day to another, or of one day: "27 Nov – 26 Dec 2026", "2 Mar 2026". */
export const periodWords = ({ from, to }: { from: string; to: string }, locale: Locale) =>
  dayFormat(locale).formatRange(new Date(from), new Date(to))

/** The names of what a filter's id says, null while they are not known. */
export interface FilterNames {
  customer: string | null
  topic: string | null
}

/** The filters in force, as they go on from the period: "customer Brightfield, priority High". */
export function filterWords(filters: StatisticsFilters, names: FilterNames, { t }: Pick<I18n, 't'>): string {
  const words = [
    filters.customer && t('statistics.withCustomer', { name: names.customer ?? '…' }),
    filters.topic && t('statistics.withTopic', { name: names.topic ?? '…' }),
    filters.priority && t('statistics.withPriority', { name: t(`priority.${filters.priority}`) }),
    filters.origin && t('statistics.withOrigin', { name: t(`statistics.origin.${filters.origin}`) }),
  ].filter(Boolean)
  return words.length > 0 ? words.join(', ') : t('statistics.noFilters')
}

/** How a figure changed against the period before: an arrow, if it did, and the words that say it. */
export function changeWords(
  { value, before, change_percent: percent }: StatisticsFigure,
  { t, formatNumber }: Pick<I18n, 't' | 'formatNumber'>,
): { arrow: '▲' | '▼' | null; words: string } {
  if (before === null || before === undefined) return { arrow: null, words: t('statistics.change.unknown') }
  const than = formatNumber(before)
  if (value === before) {
    return { arrow: null, words: before === 0 ? t('statistics.change.stillNone') : t('statistics.change.same', { before: than }) }
  }
  const more = value > before
  const arrow = more ? '▲' : '▼'
  // From none there is no percentage to give.
  if (percent === null || percent === undefined) return { arrow, words: t('statistics.change.fromNone') }
  // A change that rounds to nothing is still one.
  const size = percent === 0 ? t('statistics.change.lessThanOne') : `${formatNumber(Math.abs(percent))}%`
  return { arrow, words: t(more ? 'statistics.change.more' : 'statistics.change.fewer', { size, before: than }) }
}

/**
 * Why the core would refuse a period from a day to another, each a day of the calendar: it ends
 * before it starts, is longer than three years or is out of the years it counts; null when it is one.
 */
export function periodProblem({ from, to }: { from: string; to: string }): 'order' | 'length' | 'years' | null {
  if (from < '2000' || to < '2000' || from >= '3000' || to >= '3000') return 'years'
  if (to < from) return 'order'
  // Compared as they are written: 29 February three years later is after 28 February.
  return to >= `${Number(from.slice(0, 4)) + 3}${from.slice(4)}` ? 'length' : null
}
