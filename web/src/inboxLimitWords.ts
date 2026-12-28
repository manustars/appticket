// Where the messages waiting in the inbox stand by the inbox time limit, in words for agents.
import type { InboxCount, InboxMessageTimeLimit } from './api/client'
import type { I18n } from './i18n/translate'
import { hoursAndMinutes } from './queue'
import type { StandingLine } from './StandingTag'

/**
 * How much of the limit is left, or by how much the message is past it: "20 min left", "Only 14 min
 * left" when near, "Past the limit by 1 h 05". The core counts it as the limit is counted, in the
 * hours of the default SLA, so that of a limit of an hour never more than an hour is left. Nothing
 * of those hours may have gone by since, as at night: then it is only past.
 */
export function timeLimitWords({ state, seconds_left: left }: InboxMessageTimeLimit, t: I18n['t']): string {
  const ms = Math.abs(left) * 1000
  const underMinute = ms < 60_000
  if (state === 'past') {
    return underMinute ? t('inbox.limit.past') : t('inbox.limit.pastBy', { time: hoursAndMinutes(ms, t) })
  }
  if (state === 'near') {
    return underMinute ? t('inbox.limit.nearUnderMinute') : t('inbox.limit.near', { time: hoursAndMinutes(ms, t) })
  }
  return underMinute ? t('inbox.limit.leftUnderMinute') : t('inbox.limit.left', { time: hoursAndMinutes(ms, t) })
}

/** Where the inbox stands, shown where there is room for one: past the limit as soon as one message is. */
export function inboxStanding({ near, past }: InboxCount): 'near' | 'past' | null {
  if (past > 0) return 'past'
  return near > 0 ? 'near' : null
}

/** How many messages are past the limit, then how many near it: a line for each that has any. */
export function inboxLimitLines(
  { near, past }: InboxCount, t: I18n['t'],
): StandingLine[] {
  const lines: StandingLine[] = []
  if (past > 0) lines.push({ standing: 'past', words: t('inbox.limit.howManyPast', { count: past }) })
  if (near > 0) lines.push({ standing: 'near', words: t('inbox.limit.howManyNear', { count: near }) })
  return lines
}
