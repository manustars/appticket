// What the statistics page says in words: its period, the filters in force, how a figure changed
// against the period before, the days, weeks or months a chart goes by, and why a period cannot be asked for.
import type {
  StatisticsFigure, StatisticsOpenOfAge, StatisticsOverview, StatisticsShare, StatisticsInboxMessages, StatisticsInboxMessagesFigure,
  StatisticsTicketsInBucket, StatisticsTicketsOverTime,
} from './api/client'
import type { Slot } from './chart'
import type { PlainKey } from './i18n/catalog'
import { formattingLocale, type Locale } from './i18n/locale'
import type { I18n } from './i18n/translate'
import type { StatisticsFilters } from './route'
import { dayFormat } from './slaWords'

/** A day, given as `2026-11-27`: "27 Nov 2026". */
export const dayWords = (day: string, locale: Locale) => dayFormat(locale).format(new Date(day))

/** A period from a day to another, or of one day: "27 Nov – 26 Dec 2026", "2 Mar 2026". */
export const periodWords = ({ from, to }: { from: string; to: string }, locale: Locale) =>
  dayFormat(locale).formatRange(new Date(from), new Date(to))

/** The names of what a filter's id says, null while they are not known. */
export interface FilterNames {
  customer: string | null
  topic: string | null
  agent: string | null
}

/** The filters in force, as they go on from the period: "customer Brightfield, priority High". */
export function filterWords(filters: StatisticsFilters, names: FilterNames, { t }: Pick<I18n, 't'>): string {
  const words = [
    filters.customer && t('statistics.withCustomer', { name: names.customer ?? '…' }),
    filters.topic && t('statistics.withTopic', { name: names.topic ?? '…' }),
    filters.priority && t('statistics.withPriority', { name: t(`priority.${filters.priority}`) }),
    filters.origin && t('statistics.withOrigin', { name: t(`statistics.origin.${filters.origin}`) }),
    filters.agent && t('statistics.withAgent', { name: names.agent ?? '…' }),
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

/** What the figures over time of any tab have. */
interface ToldOverTime {
  bucket_size: StatisticsTicketsOverTime['bucket_size']
  buckets: { whole: boolean }[]
}

type Numbers = Pick<I18n, 't' | 'formatNumber'>

/**
 * How the deadlines met or missed changed, in words of their own where there were none before, or
 * where the help desk had no SLA for the whole of the period before.
 */
export function deadlinesChangeWords(figure: StatisticsFigure, i18n: Numbers): ReturnType<typeof changeWords> {
  const { before } = figure
  if (before === null || before === undefined) return { arrow: null, words: i18n.t('statistics.sla.change.noSlaBefore') }
  return feminineChangeWords(figure, i18n)
}

/**
 * How a figure changed whose none before is said in the feminine by the languages that tell them
 * apart, as of deadlines or of remote sessions in Italian.
 */
export function feminineChangeWords(figure: StatisticsFigure, i18n: Numbers): ReturnType<typeof changeWords> {
  if (figure.before !== 0) return changeWords(figure, i18n)
  return figure.value > 0
    ? { arrow: '▲', words: i18n.t('statistics.change.fromNoneFeminine') }
    : { arrow: null, words: i18n.t('statistics.change.stillNoneFeminine') }
}

/**
 * A share of deadlines met, or of proposals accepted: "90%", or a dash where there is none to have a
 * share of. A few of many are not none.
 */
export function percentWords({ met, percent }: Pick<StatisticsShare, 'met' | 'percent'>, { t, formatNumber }: Numbers): string {
  if (percent === null || percent === undefined) return '–'
  return percent === 0 && met > 0 ? t('statistics.change.lessThanOne') : `${formatNumber(percent)}%`
}

/** How many deadlines were met of those ended, or proposals accepted of those decided: "9 of 10". */
export const metWords = ({ met, of }: Pick<StatisticsShare, 'met' | 'of'>, { t, formatNumber }: Numbers) =>
  t('statistics.sla.met', { met: formatNumber(met), of: formatNumber(of) })

/** The two together, "90% (9 of 10)", and that there is no share where no deadline ended. */
export function shareWords(share: StatisticsShare, i18n: Numbers): string {
  const { t, formatNumber } = i18n
  if (share.of === 0) return t('statistics.sla.noneEnded')
  return t('statistics.sla.share', {
    percent: percentWords(share, i18n), met: formatNumber(share.met), of: formatNumber(share.of),
  })
}

/** What of a share its words are made of. */
type Counted = Pick<StatisticsShare, 'met' | 'of' | 'percent'>

/** Some tickets of others, as a share its words are made of. */
export const ticketsShare = ({ tickets, of, percent }: { tickets: number; of: number; percent?: number | null }): Counted =>
  ({ met: tickets, of, percent })

/**
 * How a share changed against the period before: an arrow, if it did, and the words that say it,
 * those of `noneBefore` where there was nothing then to have a share of.
 */
export function shareChangeWords(
  { before, ...share }: Counted & { before: Counted }, i18n: Numbers,
  noneBefore: PlainKey = 'statistics.sla.change.noneBefore',
): { arrow: '▲' | '▼' | null; words: string } {
  const { t } = i18n
  if (before.of === 0) return { arrow: null, words: t(noneBefore) }
  const than = percentWords(before, i18n)
  if (share.of === 0) return { arrow: null, words: t('statistics.sla.change.before', { before: than }) }
  // The shares themselves, not as they are rounded: two that differ may read the same.
  const change = share.met * before.of - before.met * share.of
  if (change === 0) return { arrow: null, words: t('statistics.change.same', { before: than }) }
  const little = share.percent === before.percent
  return change > 0
    ? { arrow: '▲', words: t(little ? 'statistics.sla.change.littleUp' : 'statistics.sla.change.up', { before: than }) }
    : { arrow: '▼', words: t(little ? 'statistics.sla.change.littleDown' : 'statistics.sla.change.down', { before: than }) }
}

/** The inbox messages of a period, as a share its words are made of: those sorted within the limit are the ones met. */
export const inboxShare = ({ within, of, percent }: StatisticsInboxMessages): Counted => ({ met: within, of, percent })

/**
 * How many inbox messages were sorted in time of how many, and how many of the others still wait, if any.
 * That none waits is said only where they are looked for: not of a period that today is not in, nor
 * `byTicket`, with a filter by what only a ticket has.
 */
export function inboxWords(
  { within, of, still_waiting: waiting }: StatisticsInboxMessagesFigure, byTicket: boolean, { t, formatNumber }: Numbers,
): string {
  if (of === 0) return t(waiting === 0 && !byTicket ? 'statistics.sla.inbox.noneNorWaiting' : 'statistics.sla.inbox.none')
  if (!waiting) return t('statistics.sla.inbox.of', { within: formatNumber(within), count: of })
  return t('statistics.sla.inbox.ofWithWaiting', {
    within: formatNumber(within), of: formatNumber(of), past: formatNumber(of - within), waiting: formatNumber(waiting),
  })
}

/**
 * How the share of inbox messages sorted in time changed. While some wait past the limit no rise or fall
 * is said: this period counts them and the period before counts only messages sorted.
 */
export function inboxChangeWords(figure: StatisticsInboxMessagesFigure, i18n: Numbers): ReturnType<typeof shareChangeWords> {
  const { before } = figure
  if (figure.still_waiting && before.of > 0) {
    return { arrow: null, words: i18n.t('statistics.sla.inbox.beforeSorted', { before: percentWords(inboxShare(before), i18n) }) }
  }
  return shareChangeWords({ ...inboxShare(figure), before: inboxShare(before) }, i18n, 'statistics.sla.inbox.noneBefore')
}

/** How the figures over time are told, and that a week or a month at an end of the period can be cut. */
export function overTimeWords({ bucket_size: size, buckets }: ToldOverTime, { t }: Pick<I18n, 't'>): string {
  const cut = buckets.some(({ whole }) => !whole)
  return size === 'day' || !cut ? t(`statistics.by.${size}`) : t(`statistics.by.${size}Cut`)
}

/**
 * What is said in place of the figures over time when there is none to show, undefined when there is:
 * that no ticket was resolved only of a period in which every solution was recorded.
 */
export function noneOverTime(
  { period, complete_from: completeFrom, opened, resolved }:
    Pick<StatisticsOverview, 'period' | 'complete_from' | 'opened' | 'resolved'>,
  { t }: Pick<I18n, 't'>,
): string | undefined {
  if (opened.value > 0 || resolved.value > 0) return undefined
  return t(completeFrom && period.from < completeFrom ? 'statistics.overTime.noneRecorded' : 'statistics.overTime.none')
}

/** What the cards of the tickets opened in the period say when there is none, undefined when there is one. */
export const noneOpened = ({ opened }: Pick<StatisticsOverview, 'opened'>, { t }: Pick<I18n, 't'>): string | undefined =>
  opened.value > 0 ? undefined : t('statistics.noneOpened')

/** A period as the key of a chart over it, which starts anew with another. */
export const periodKey = ({ from, to }: { from: string; to: string }) => `${from} ${to}`

/**
 * A day, a week or a month as a chart names it: "Sun 29 Nov 2026", "23 – 29 Nov 2026", "November
 * 2026", and one that is cut by its days in the period. Its note says that it is, and that what was
 * resolved in it is not all known, when it starts before the day the figures are complete from.
 */
export function bucketSlot(
  { from, to, whole }: Pick<StatisticsTicketsInBucket, 'from' | 'to' | 'whole'>,
  size: StatisticsTicketsOverTime['bucket_size'],
  completeFrom: string | null | undefined,
  { t, locale }: Pick<I18n, 't' | 'locale'>,
): Slot {
  const first = (options: Intl.DateTimeFormatOptions) =>
    new Intl.DateTimeFormat(formattingLocale(locale), { ...options, timeZone: 'UTC' }).format(new Date(from))
  const notes = [
    size !== 'day' && !whole && t(`statistics.bucket.${size}Cut`),
    completeFrom && from < completeFrom && t('statistics.bucket.incomplete'),
  ].filter(Boolean)
  return {
    label: first(size === 'month' ? { month: 'short', year: 'numeric' } : { day: 'numeric', month: 'short' }),
    name: size === 'day' ? first({ weekday: 'short', day: 'numeric', month: 'short', year: 'numeric' })
      : size === 'month' && whole ? first({ month: 'long', year: 'numeric' })
        : periodWords({ from, to }, locale),
    note: notes.join('. ') || undefined,
  }
}

/** What the tickets still open over time are told from. */
type StillOpen = Pick<StatisticsTicketsInBucket, 'from' | 'to' | 'whole' | 'open_at_end'>

/**
 * A day, a week or a month as the tickets still open at its end name it: nothing is missing of one
 * that is cut, as its last day in the period says how many, and one with no answer says why it has
 * none, that they were not recorded yet or that it is still to come.
 */
export function stillOpenSlot(
  bucket: StillOpen,
  size: StatisticsTicketsOverTime['bucket_size'],
  completeFrom: string | null | undefined,
  i18n: Pick<I18n, 't' | 'locale'>,
): Slot {
  const { label, name } = bucketSlot(bucket, size, null, i18n)
  if (bucket.open_at_end !== null && bucket.open_at_end !== undefined) return { label, name }
  return { label, name, note: i18n.t(isBefore(bucket, completeFrom) ? 'statistics.stillOpen.notRecorded' : 'statistics.stillOpen.toCome') }
}

const isBefore = ({ to }: Pick<StillOpen, 'to'>, completeFrom: string | null | undefined) =>
  Boolean(completeFrom && to < completeFrom)

/**
 * What is said in place of the tickets still open over time when there is none to show, undefined when
 * there is: that there was none only where all of them are known, but for the days still to come.
 */
export function noneStillOpen(
  buckets: StillOpen[], completeFrom: string | null | undefined, { t }: Pick<I18n, 't'>,
): string | undefined {
  const known = buckets.filter(({ open_at_end: open }) => open !== null && open !== undefined)
  const unknown = buckets.some((bucket) => !known.includes(bucket) && isBefore(bucket, completeFrom))
  if (known.length === 0) return t(unknown ? 'statistics.stillOpen.noneRecorded' : 'statistics.stillOpen.allToCome')
  return unknown || known.some(({ open_at_end: open }) => open !== 0) ? undefined : t('statistics.stillOpen.none')
}

/** How many days ago the tickets of a band were opened: "Today", "1–3 d" for "1 to 3 days ago". */
export function ageSlot({ from_days: from, to_days: to }: Omit<StatisticsOpenOfAge, 'tickets'>, { t }: Pick<I18n, 't'>): Slot {
  if (to === null || to === undefined) {
    // The band starts the day after so many days.
    const days = from - 1
    return { label: t('statistics.age.overShort', { days }), name: t('statistics.age.over', { days }) }
  }
  if (to === 0) return { label: t('statistics.age.today'), name: t('statistics.age.today') }
  return { label: t('statistics.age.betweenShort', { from, to }), name: t('statistics.age.between', { from, to }) }
}

/** An hour of the day, from 0 to 23, by its two ends: "09:00–10:00". The last ends at midnight, 00:00. */
export const hourWords = (hour: number) =>
  [hour, (hour + 1) % 24].map((h) => `${String(h).padStart(2, '0')}:00`).join('–')

/**
 * Whether a day of a date field is still being typed: the field is empty until the day is whole, and
 * gives a year as far as its digits go, 0002, 0020 and 0202 on the way to 2026.
 */
export const beingTyped = (day: string) => day < '1000'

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
