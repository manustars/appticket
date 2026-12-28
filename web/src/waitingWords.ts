// What a waiting ticket waits for in words: for agents, on its row of the bench and beside its state,
// and for requesters, in the portal.
import type { TicketDetail } from './api/client'
import type { I18n } from './i18n/translate'
import { formattingLocale, type Locale } from './i18n/locale'

/** The ticket's waiting reason and the day of an agreed intervention, as every read of it gives them. */
export type WaitsFor = Pick<TicketDetail, 'waiting_reason' | 'agreed_date'>

/** The same with how the day agreed stands, where the core says it: to agents alone, by its own clock. */
export type WaitsForAsItStands = WaitsFor & Partial<Pick<TicketDetail, 'agreed_date_reached'>>

export const reasonOf = ({ waiting_reason = null, agreed_date = null }: WaitsFor): WaitsFor => ({ waiting_reason, agreed_date })

/** Whether both wait for the same, until the same day. */
export const sameReason = (a: WaitsFor, b: WaitsFor): boolean =>
  (a.waiting_reason ?? null) === (b.waiting_reason ?? null) && (a.agreed_date ?? null) === (b.agreed_date ?? null)

type Words = Pick<I18n, 't' | 'locale'>

/**
 * The day an intervention is agreed for: "Thu 14 Jan 2027". With the day of the week Italian needs no
 * article before it, which would change with the day's number. By the clock of UTC, as the day comes
 * without a time: the browser's own would write the day before, west of Greenwich.
 */
export const agreedDayWords = (day: string, locale: Locale) =>
  new Intl.DateTimeFormat(formattingLocale(locale), {
    weekday: 'short', day: 'numeric', month: 'short', year: 'numeric', timeZone: 'UTC',
  }).format(new Date(day))

const agreedKeys = { today: 'waiting.agreedToday', passed: 'waiting.agreedPassed' } as const

/**
 * The ticket's waiting reason for agents, with the day agreed, and whether that is today or has passed;
 * null for one that does not wait.
 */
export function waitingWords(ticket: WaitsForAsItStands, { t, locale }: Words): string | null {
  const { waiting_reason: reason, agreed_date: date, agreed_date_reached: reached } = ticket
  if (!reason) return null
  if (reason === 'agreed_intervention' && date) {
    return t(reached ? agreedKeys[reached] : 'waiting.agreedFor', { date: agreedDayWords(date, locale) })
  }
  return t(`waitingReason.${reason}`)
}

/**
 * The same for a requester. A ticket that waits for the customer waits for them, or for a colleague
 * whose ticket a key requester reads: an answer is expected from their side. The day agreed is told as
 * it is, also once it has passed.
 */
export const portalWaitingWords = (ticket: WaitsFor, words: Words): string | null =>
  (ticket.waiting_reason === 'customer' ? words.t('portal.waiting.customer') : waitingWords(reasonOf(ticket), words))
