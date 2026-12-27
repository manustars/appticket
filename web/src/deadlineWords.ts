// The deadlines of tickets in words for agents: when one is due, and by how much one was late.
import type { StatisticsMissedDeadline } from './api/client'
import { dayOf, shortTime, timeOfDay } from './dates'
import { hoursWords } from './durationWords'
import type { I18n } from './i18n/translate'

/**
 * When a deadline is due, or was, by the calendar of the reader's browser, always with its time:
 * "today, 14:05", "yesterday, 17:30", and on another day "28 Dec, 09:00", with the year when it is not
 * this one.
 */
export function dueWords(at: string, now: number, { t, locale }: Pick<I18n, 't' | 'locale'>): string {
  const time = timeOfDay(at, locale)
  const on = dayOf(at, now)
  if (on === 'today') return t('bench.when.today', { time })
  if (on === 'yesterday') return t('deadline.when.yesterday', { time })
  return t('deadline.when.another', { day: shortTime(at, now, locale), time })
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
