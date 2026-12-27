// The deadlines of tickets in words for agents: when one is due, and by how much one was late.
import type { StatisticsMissedDeadline } from './api/client'
import { hoursWords } from './durationWords'
import { formattingLocale } from './i18n/locale'
import type { I18n } from './i18n/translate'

/**
 * When a deadline is due, or was, by the calendar of the reader's browser: "today, 14:05", and on
 * another day always with its time too, "28 Dec, 09:00", and its year when it is not this one.
 */
export function dueWords(at: string, now: number, { t, locale }: Pick<I18n, 't' | 'locale'>): string {
  const [due, today] = [new Date(at), new Date(now)]
  const written = (options: Intl.DateTimeFormatOptions) =>
    new Intl.DateTimeFormat(formattingLocale(locale), options).format(due)
  const time = written({ timeStyle: 'short' })
  if (due.toDateString() === today.toDateString()) return t('bench.when.today', { time })
  const year = due.getFullYear() === today.getFullYear() ? {} : { year: 'numeric' as const }
  return `${written({ day: 'numeric', month: 'short', ...year })}, ${time}`
}

/**
 * By how much a deadline was late, in the hours it counts in: "9 h 42". None of them may have gone by,
 * as when it was due at the end of a day and ended that evening; and they may not be countable.
 */
export function lateWords(
  { late_seconds: late }: Pick<StatisticsMissedDeadline, 'late_seconds'>, i18n: Pick<I18n, 't' | 'formatNumber'>,
): string {
  if (late === null || late === undefined) return i18n.t('statistics.sla.lateNotCounted')
  return late === 0 ? i18n.t('statistics.sla.lateOutsideHours') : hoursWords(late, i18n)
}
