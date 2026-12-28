// The deadlines of tickets in words for agents: when one is due, and by how much one was late; and the
// nearest one of a ticket, on its row of the bench and in the sentence of the open ticket; and how many
// tickets have missed a deadline or are near one.
import type { AtRiskCount, StatisticsMissedDeadline, TicketDeadline, TicketDetail } from './api/client'
import { dayOf, shortTime, timeOfDay } from './dates'
import { hoursWords } from './durationWords'
import { formattingLocale } from './i18n/locale'
import type { I18n } from './i18n/translate'
import { hoursAndMinutes, waitWords } from './queue'
import { priorityTimesWords, timeWords } from './slaWords'
import type { Standing } from './StandingTag'
import { agreedDayWords } from './waitingWords'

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

/** The icon of each state the core gives a deadline (StandingTag.tsx). */
export const standings = {
  running: 'running', at_risk: 'near', missed: 'past', stopped: 'stopped', met: 'met',
} as const satisfies Record<TicketDeadline['state'], Standing>

type Words = Pick<I18n, 't' | 'locale'>

const minute = 60_000

/** What the nearest deadline of a ticket is told by. */
type OfDeadlines = Pick<TicketDetail, 'deadlines' | 'sla'>

/**
 * The nearest of a ticket's deadlines, as it stands at `now`: when it is due, whether its time counts
 * at all hours, how much is left and how late it is. There can be several of a kind; null when none is
 * to come.
 *
 * The core says whether it is at risk or missed, as it counts the hours of the SLA. The reader's clock
 * only takes it further between two readings: past its due instant it is missed, whatever the core said
 * last, and one the core says is missed stays so on a clock that is behind.
 */
function nearestOf({ deadlines, sla }: OfDeadlines, now: number) {
  const nearest = deadlines.find((deadline) => deadline.nearest)
  if (!nearest?.due_at) return null
  const { kind, state, due_at: at, seconds_left: counted } = nearest
  const due = Date.parse(at)
  const left = due - now
  // What the core counts is less than the clock has while a night, or any time out of the coverage, is
  // still between, which is no time that is left. The lower of the two never grows as time passes. Under
  // a minute the difference is only that of the two clocks, or the age of the count.
  const counts = counted == null || sla?.times.at_all_hours ? left : Math.min(counted * 1000, left)
  return {
    kind, at, due,
    /** Whether the time left is of the hours of the SLA, and not simply until it is due. */
    inHours: left - counts >= minute,
    standing: left < 0 ? 'past' : standings[state],
    left: counts,
  }
}

type Nearest = NonNullable<ReturnType<typeof nearestOf>>

/**
 * In how many milliseconds, from `now`, the words for a ticket's nearest deadline may change by
 * themselves: as another whole minute goes by, once it is past its due instant, and as the day changes.
 * Null without one.
 */
export function wordsChangeIn(ticket: OfDeadlines, now: number): number | null {
  const nearest = nearestOf(ticket, now)
  if (!nearest) return null
  const day = new Date(now)
  const midnight = new Date(day.getFullYear(), day.getMonth(), day.getDate() + 1).getTime() - now
  const left = nearest.due - now
  if (left < 0) return Math.min(minute - (-left % minute), midnight)
  // A minute is whole until its last instant, the due one too.
  return Math.min(nearest.standing === 'near' ? (left % minute) + 1 : left + 1, midnight)
}

/**
 * The day and the time of a deadline due neither today nor yesterday: "Mon 28 Dec, 09:00", with the
 * year when it is not this one. With the day of the week Italian needs no article before it, which would
 * change with the day's number.
 */
function dayAndTime(at: string, now: number, { t, locale }: Words): string {
  const due = new Date(at)
  const day = new Intl.DateTimeFormat(formattingLocale(locale), {
    weekday: 'short', day: 'numeric', month: 'short',
    ...(due.getFullYear() !== new Date(now).getFullYear() && { year: 'numeric' }),
  }).format(due)
  return t('deadline.when.another', { day, time: timeOfDay(at, locale) })
}

/** "Reply by 14:30" of today, and with the day of any other. */
function byWords({ kind, at }: Nearest, now: number, words: Words): string {
  const { t, locale } = words
  const deadline = t(`deadline.of.${kind}`)
  return dayOf(at, now) === 'today' ? t('deadline.byTime', { deadline, time: timeOfDay(at, locale) })
    : t('deadline.byDay', { deadline, when: dayAndTime(at, now, words) })
}

/** "Reply late by 12 min", by the clock. */
const lateBy = ({ kind, at }: Nearest, now: number, { t }: Words): string =>
  t('deadline.lateBy', { deadline: t(`deadline.of.${kind}`), time: waitWords(at, now, t) })

/**
 * The nearest deadline on a ticket's row, and its icon: by when, how much is left once it is at risk,
 * or by how much it was missed. What is left is told by the clock, but while a night, or any time that
 * the SLA does not count, is still between: of the hours of the SLA, with by when. Null for a ticket
 * without one: it has no deadline, or they have all ended or stopped.
 */
export function rowDeadline(ticket: OfDeadlines, now: number, words: Words): { standing: Standing; words: string } | null {
  const nearest = nearestOf(ticket, now)
  if (!nearest) return null
  const { t } = words
  const { standing, kind, left, inHours } = nearest
  if (standing === 'past') return { standing, words: lateBy(nearest, now, words) }
  if (standing !== 'near') return { standing, words: byWords(nearest, now, words) }
  const time = left < minute ? t('bench.wait.underMinute') : hoursAndMinutes(left, t)
  return {
    standing,
    words: inHours ? t('deadline.byWithLeft', { by: byWords(nearest, now, words), time })
      : t('deadline.in', { deadline: t(`deadline.of.${kind}`), time }),
  }
}

/** The nearest deadline of the open ticket in a sentence or two, whose row says it in short. */
function nearestSentence(nearest: Nearest, now: number, words: Words): string {
  const { t } = words
  const { standing, at, left, inHours } = nearest
  if (standing === 'past') {
    const when = dayOf(at, now) === 'another' ? dayAndTime(at, now, words) : dueWords(at, now, words)
    return t('deadline.sentence.late', { late: lateBy(nearest, now, words), when })
  }
  const by = byWords(nearest, now, words)
  if (standing !== 'near') return t('deadline.sentence', { words: by })
  if (left < minute) return t('deadline.sentence.seconds', { by })
  return t(inHours ? 'deadline.sentence.leftInHours' : 'deadline.sentence.left', { by, time: hoursAndMinutes(left, t) })
}

type OfTicket = Pick<TicketDetail, 'state' | 'priority' | 'waiting_reason' | 'agreed_date' | 'sla' | 'deadlines'>

/** Why the solution time of a waiting ticket is stopped; a ticket that does not wait has no reason. */
function stoppedSentence({ waiting_reason: reason, agreed_date: date }: OfTicket, { t, locale }: Words): string {
  if (!reason) return t('deadline.stopped.solution')
  if (reason === 'agreed_intervention' && date) return t('deadline.stopped.agreed', { date: agreedDayWords(date, locale) })
  return t(reason === 'third_party' ? 'deadline.stopped.thirdParty' : 'deadline.stopped.customer')
}

/**
 * What the open ticket says of its deadlines, with the icon of where they stand, if any: its nearest
 * one, else that its solution time is stopped and why, else, once it is resolved or closed, how its
 * last solution was. `sla` names the SLA the ticket took with the time that gives its priority for
 * that deadline, or all it gives when there is none to come. It is null without an SLA, which the
 * words then say, and beside how a solution was: the priority or the customer may have changed since,
 * and the ticket stays judged by the time it had.
 */
export function ticketDeadline(
  ticket: OfTicket, now: number, words: Words,
): { standing: Standing | null; words: string; sla: string | null } {
  const { t } = words
  const { state, deadlines, sla } = ticket
  if (!sla) return { standing: null, words: t('deadline.noSla'), sla: null }
  const slaGives = (kind?: TicketDeadline['kind']) => {
    const { times } = sla
    const time = kind && times[kind]
    return t(times.at_all_hours && (times.first_response || times.solution) ? 'deadline.slaGivesAtAllHours' : 'deadline.slaGives', {
      name: sla.name,
      priority: t(`priority.${ticket.priority}`),
      times: time ? timeWords(time, words) : priorityTimesWords(times, words),
    })
  }
  const nearest = nearestOf(ticket, now)
  if (nearest) return { standing: nearest.standing, words: nearestSentence(nearest, now, words), sla: slaGives(nearest.kind) }
  if (deadlines.some((deadline) => deadline.state === 'stopped')) {
    return { standing: standings.stopped, words: stoppedSentence(ticket, words), sla: slaGives('solution') }
  }
  // Of several, one took the place of the other: the ticket is judged at the last.
  const last = deadlines.findLast((deadline) => deadline.kind === 'solution')
  if (last && (state === 'resolved' || state === 'closed')) {
    return { standing: standings[last.state], words: t(last.state === 'met' ? 'deadline.solutionMet' : 'deadline.solutionMissed'), sla: null }
  }
  return { standing: null, words: t('deadline.none'), sla: slaGives() }
}

/**
 * How many of the tickets at risk now have missed a deadline that has not ended, then how many are only
 * near one: a line for each that has any.
 */
export function atRiskLines(
  { tickets, missed }: AtRiskCount, t: I18n['t'],
): { standing: 'near' | 'past'; words: string }[] {
  const near = (tickets ?? 0) - missed
  const lines = []
  if (missed > 0) lines.push({ standing: 'past' as const, words: t('bench.box.atRisk.past', { count: missed }) })
  if (near > 0) lines.push({ standing: 'near' as const, words: t('bench.box.atRisk.near', { count: near }) })
  return lines
}
