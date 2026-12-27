// The deadlines of tickets in words for agents: when one is due, and by how much one was late; and the
// nearest one of a ticket, on its row of the bench and in the sentence of the open ticket.
import type { StatisticsMissedDeadline, TicketDeadline, TicketDetail } from './api/client'
import { dayOf, shortTime, timeOfDay } from './dates'
import { hoursWords } from './durationWords'
import type { I18n } from './i18n/translate'
import { hoursAndMinutes, waitWords } from './queue'
import { dayFormat, priorityTimesWords, timeWords } from './slaWords'
import type { Standing } from './StandingTag'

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

type Words = Pick<I18n, 't' | 'locale'>

const minute = 60_000
const hour = 60 * minute

/** The nearest of a ticket's deadlines, with when it is due; there can be several of a kind. */
function nearestOf(deadlines: readonly TicketDeadline[]) {
  const nearest = deadlines.find((deadline) => deadline.nearest)
  return nearest?.due_at ? { ...nearest, due_at: nearest.due_at } : null
}

type Nearest = NonNullable<ReturnType<typeof nearestOf>>

/**
 * Where a deadline that has not ended stands at `now`. The core says whether it is at risk or missed,
 * as it counts the hours of the SLA. The reader's clock only takes it further between two readings:
 * past its due instant it is missed, whatever the core said last, and one the core says is missed
 * stays so on a clock that is behind.
 */
function standingOf({ state, due_at: due }: Nearest, now: number): 'running' | 'near' | 'past' {
  if (state === 'missed' || now > Date.parse(due)) return 'past'
  return state === 'at_risk' ? 'near' : 'running'
}

/** "Reply by 14:30" of today, and with the day of any other. */
function byWords({ kind, due_at: due }: Nearest, now: number, { t, locale }: Words): string {
  const deadline = t(`deadline.of.${kind}`)
  return dayOf(due, now) === 'today' ? t('deadline.byTime', { deadline, time: timeOfDay(due, locale) })
    : t('deadline.byDay', { deadline, when: dueWords(due, now, { t, locale }) })
}

/**
 * How much time is left until `due`, by the clock; null when it is due on another day and in more than
 * an hour: the night between is no time the SLA counts, and would read as if there were plenty.
 */
function msLeft(due: string, now: number): number | null {
  const left = Date.parse(due) - now
  return left < hour || dayOf(due, now) === 'today' ? left : null
}

/**
 * The nearest deadline on a ticket's row, and its icon: by when, how much is left once it is at risk,
 * or by how much it was missed; both amounts by the clock, in whole minutes gone by or still whole.
 * Null for a ticket without one: it has no deadline, or they have all ended or stopped.
 */
export function rowDeadline(
  deadlines: readonly TicketDeadline[], now: number, words: Words,
): { standing: Standing; words: string } | null {
  const nearest = nearestOf(deadlines)
  if (!nearest) return null
  const { t } = words
  const standing = standingOf(nearest, now)
  const deadline = t(`deadline.of.${nearest.kind}`)
  if (standing === 'past') return { standing, words: t('deadline.lateBy', { deadline, time: waitWords(nearest.due_at, now, t) }) }
  if (standing === 'running') return { standing, words: byWords(nearest, now, words) }
  const left = msLeft(nearest.due_at, now)
  if (left === null) return { standing, words: t('deadline.byAtRisk', { by: byWords(nearest, now, words) }) }
  const time = left < minute ? t('bench.wait.underMinute') : hoursAndMinutes(left, t)
  return { standing, words: t('deadline.in', { deadline, time }) }
}

/** The nearest deadline of the open ticket in a sentence or two, whose row says it in short. */
function nearestSentence(nearest: Nearest, now: number, words: Words): string {
  const { t } = words
  const standing = standingOf(nearest, now)
  if (standing === 'past') {
    return t('deadline.sentence.late', {
      deadline: t(`deadline.of.${nearest.kind}`), when: dueWords(nearest.due_at, now, words), time: waitWords(nearest.due_at, now, t),
    })
  }
  const by = byWords(nearest, now, words)
  if (standing === 'running') return t('deadline.sentence', { words: by })
  const left = msLeft(nearest.due_at, now)
  if (left === null) return t('deadline.sentence', { words: t('deadline.byAtRisk', { by }) })
  return left < minute ? t('deadline.sentence.seconds', { by }) : t('deadline.sentence.left', { by, time: hoursAndMinutes(left, t) })
}

type OfTicket = Pick<TicketDetail, 'state' | 'priority' | 'waiting_reason' | 'agreed_date' | 'sla' | 'deadlines'>

/** Why the solution time of a waiting ticket is stopped; a ticket that does not wait has no reason. */
function stoppedSentence({ waiting_reason: reason, agreed_date: date }: OfTicket, { t, locale }: Words): string {
  if (!reason) return t('deadline.stopped.solution')
  if (reason === 'agreed_intervention' && date) {
    return t('deadline.stopped.agreed', { date: dayFormat(locale).format(new Date(date)) })
  }
  return t(reason === 'third_party' ? 'deadline.stopped.thirdParty' : 'deadline.stopped.customer')
}

/**
 * What the open ticket says of its deadlines, with the icon of where they stand, if any: its nearest
 * one, else that its solution time is stopped and why, else, once it is resolved or closed, how the
 * last solution was. `sla` names the SLA the ticket took with the time that gives its priority for
 * that deadline, or all it gives when it is about none; null without an SLA, which the words then say.
 */
export function ticketDeadline(
  ticket: OfTicket, now: number, words: Words,
): { standing: Standing | null; words: string; sla: string | null } {
  const { t } = words
  const { state, deadlines, sla } = ticket
  if (!sla) return { standing: null, words: t('deadline.noSla'), sla: null }
  const slaGives = (kind?: TicketDeadline['kind']) => {
    const time = kind && sla.times[kind]
    return t('deadline.slaGives', {
      name: sla.name,
      priority: t(`priority.${ticket.priority}`),
      times: time ? timeWords(time, words) : priorityTimesWords(sla.times, words),
    })
  }
  const nearest = nearestOf(deadlines)
  if (nearest) return { standing: standingOf(nearest, now), words: nearestSentence(nearest, now, words), sla: slaGives(nearest.kind) }
  if (deadlines.some((deadline) => deadline.state === 'stopped')) {
    return { standing: 'stopped', words: stoppedSentence(ticket, words), sla: slaGives('solution') }
  }
  // Of several, one took the place of the other: the ticket is judged at the last.
  const last = deadlines.findLast((deadline) => deadline.kind === 'solution')
  if (last && (state === 'resolved' || state === 'closed')) {
    const met = last.state === 'met'
    return { standing: met ? 'met' : 'past', words: t(met ? 'deadline.solutionMet' : 'deadline.solutionMissed'), sla: slaGives('solution') }
  }
  return { standing: null, words: t('deadline.none'), sla: slaGives() }
}
