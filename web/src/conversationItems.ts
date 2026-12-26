// What the open ticket's conversation holds, apart from how it is drawn (Conversation.tsx): what was
// written on the ticket and the changes of its history, in the order they came; and the words for a
// change.
import type { TicketChange, TicketDetail, TimelineEntry } from './api/client'
import type { I18n } from './i18n/translate'

type Changed = TicketChange['change']

/** A change of the history that the conversation shows: of state, or of customer. */
export type ShownChange = TicketChange & { change: Extract<Changed, { kind: 'state' | 'customer' }> }

export type ConversationItem =
  | { kind: 'entry'; at: string; entry: TimelineEntry }
  | { kind: 'change'; at: string; change: ShownChange }

const isShown = (change: TicketChange): change is ShownChange =>
  change.change.kind === 'state' || change.change.kind === 'customer'

/** An instant's digits under the second, up to nanoseconds: the core leaves out those that are 0 at the end. */
const fraction = (at: string) => (/\.(\d+)/.exec(at)?.[1] ?? '').padEnd(9, '0')

/** Whether `a` comes before `b`: the core's instants are finer than the milliseconds of a Date. */
function isBefore(a: string, b: string): boolean {
  const apart = Date.parse(a) - Date.parse(b)
  return apart !== 0 ? apart < 0 : fraction(a) < fraction(b)
}

/**
 * What was written on the ticket, oldest first as the core gives it, with the changes of its
 * `history`, which comes newest first, each in its place. A message and the change it makes, as a
 * reply that leaves the ticket waiting, have one instant: the message comes first.
 */
export function conversationOf(timeline: readonly TimelineEntry[], history: readonly TicketChange[]): ConversationItem[] {
  const changes = history.filter(isShown).reverse()
  const items: ConversationItem[] = []
  let next = 0
  for (const entry of timeline) {
    const at = entry.kind === 'remote_session' ? entry.started_at : entry.created_at
    for (; next < changes.length && isBefore(changes[next].at, at); next++) {
      items.push({ kind: 'change', at: changes[next].at, change: changes[next] })
    }
    items.push({ kind: 'entry', at, entry })
  }
  for (const change of changes.slice(next)) items.push({ kind: 'change', at: change.at, change })
  return items
}

/** What a change did, in a few words. A customer outside the agent's customer access has no name. */
export function changeWords(change: ShownChange['change'], t: I18n['t']): string {
  if (change.kind === 'state') return t('entry.stateChanged', { state: t(`state.${change.new}`) })
  return change.new ? t('entry.customerChanged', { customer: change.new.name }) : t('entry.customerChangedOutsideAccess')
}

/**
 * Whether a message received from `address` is of the ticket's requester, by the addresses they
 * have now. Others write on a ticket too, such as a colleague in copy.
 */
export function writtenByRequester(
  address: string, requester: Pick<NonNullable<TicketDetail['requester']>, 'addresses'> | null | undefined,
): boolean {
  const wrote = address.toLowerCase()
  return requester?.addresses.some((a) => a.toLowerCase() === wrote) ?? false
}
