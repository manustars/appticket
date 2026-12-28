// What a waiting ticket waits for in words: for agents, on its row of the bench and beside its state,
// and for requesters, in the portal.
import type { TicketDetail } from './api/client'
import type { I18n } from './i18n/translate'
import { dayWords } from './statisticsWords'

/** The ticket's waiting reason and the day of an agreed intervention, as every read of it gives them. */
export type WaitsFor = Pick<TicketDetail, 'waiting_reason' | 'agreed_date'>

type Words = Pick<I18n, 't' | 'locale'>

/** The ticket's waiting reason for agents, with the day agreed; null for one that does not wait. */
export function waitingWords({ waiting_reason: reason, agreed_date: date }: WaitsFor, { t, locale }: Words): string | null {
  if (!reason) return null
  if (reason === 'agreed_intervention' && date) return t('waitingReason.agreed', { date: dayWords(date, locale) })
  return t(`waitingReason.${reason}`)
}

/**
 * The same for a requester. A ticket that waits for the customer waits for them, or for a colleague
 * whose ticket a key requester reads: an answer is expected from their side.
 */
export const portalWaitingWords = (ticket: WaitsFor, words: Words): string | null =>
  (ticket.waiting_reason === 'customer' ? words.t('portal.waiting.customer') : waitingWords(ticket, words))
