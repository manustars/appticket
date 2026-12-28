// What the open ticket's conversation holds, apart from how it is drawn (Conversation.tsx): what was
// written on the ticket and the changes of its history, in the order they came; and the words for a
// change.
import { addonName } from './addon'
import type { TicketChange, TicketDetail, TimelineEntry } from './api/client'
import type { I18n } from './i18n/translate'

type Changed = TicketChange['change']

/** A change of the history that the conversation shows: of state, of priority, of customer or of assignee. */
export type ShownChange = TicketChange & { change: Exclude<Changed, { kind: 'waiting_reason' }> }

export type ConversationItem =
  | { kind: 'entry'; at: string; entry: TimelineEntry }
  | { kind: 'change'; at: string; change: ShownChange }

const isShown = (change: TicketChange): change is ShownChange =>
  change.change.kind === 'state' || change.change.kind === 'priority' || change.change.kind === 'customer'
    || change.change.kind === 'assignee'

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

/** The ticket's requester, as far as their addresses tell who wrote a message. */
type WithAddresses = Pick<NonNullable<TicketDetail['requester']>, 'addresses'>

/** What the words for a change need of its ticket. */
type OfTicket = Pick<TicketDetail, 'timeline'> & { requester?: WithAddresses | null }

/**
 * A change in one sentence: what it changed, from what to what, and who or what made it, as far as
 * the ticket tells. Whoever made it is left out, rather than guessed, where the history gives none
 * that is known here, as a core newer than this page can. Only agents change a ticket's priority or
 * its customer, so those changes have no sentence for any other maker, and take the one without.
 */
export function changeWords({ change, made_by: by }: ShownChange, ticket: OfTicket, t: I18n['t']): string {
  if (change.kind === 'customer') return moveWords(change, by, t)
  if (change.kind === 'assignee') return assigneeWords(change, by, t)
  if (change.kind === 'priority') {
    const values = { old: t(`priority.${change.old}`), new: t(`priority.${change.new}`) }
    return by.kind === 'agent' ? t('entry.priorityChanged.agent', { ...values, name: by.agent.name }) : t('entry.priorityChanged', values)
  }
  const values = { old: t(`state.${change.old}`), new: t(`state.${change.new}`) }
  if (by.kind === 'agent') return t('entry.stateChanged.agent', { ...values, name: by.agent.name })
  if (by.kind === 'addon') {
    return t('entry.stateChanged.addon', { ...values, addon: addonName(by.addon, by.display_name) })
  }
  if (by.kind === 'message') {
    const message = messageOf(by.message_id, ticket.timeline)
    if (!message) return t('entry.stateChanged.message', values)
    return writtenByRequester(message.from_address, ticket.requester) ? t('entry.stateChanged.requester', values)
      : t('entry.stateChanged.sender', { ...values, name: message.from_name || message.from_address })
  }
  return t('entry.stateChanged', values)
}

/**
 * The message that made a change. The history names none that the ticket does not show the agent, and
 * can be read before the ticket is read again with a message just received.
 */
function messageOf(id: string | null | undefined, timeline: readonly TimelineEntry[]) {
  const entry = timeline.find((written) => written.id === id)
  return entry?.kind === 'message' ? entry : undefined
}

/** A move to another customer. One outside the agent's customer access has no name, and is said so. */
function moveWords(
  { old: from, new: to }: Extract<Changed, { kind: 'customer' }>, by: TicketChange['made_by'], t: I18n['t'],
): string {
  const name = by.kind === 'agent' ? by.agent.name : null
  if (from && to) {
    const values = { old: from.name, new: to.name }
    return name === null ? t('entry.customerChanged', values) : t('entry.customerChanged.agent', { ...values, name })
  }
  if (from) {
    const values = { old: from.name }
    return name === null ? t('entry.customerChanged.toOutside', values) : t('entry.customerChanged.agent.toOutside', { ...values, name })
  }
  if (to) {
    const values = { new: to.name }
    return name === null ? t('entry.customerChanged.fromOutside', values) : t('entry.customerChanged.agent.fromOutside', { ...values, name })
  }
  return name === null ? t('entry.customerChanged.bothOutside') : t('entry.customerChanged.agent.bothOutside', { name })
}

/**
 * A change of assignee: assigned, taken by who made it, passed on, or left to nobody, and then why when
 * nobody asked for that itself. Who moved the ticket is in the line of the move, just before.
 */
function assigneeWords(
  { old: from, new: to, because }: Extract<Changed, { kind: 'assignee' }>, by: TicketChange['made_by'], t: I18n['t'],
): string {
  const agent = by.kind === 'agent' ? by.agent : null
  const name = agent?.name ?? ''
  if (to) {
    if (!from) {
      if (!agent) return t('entry.assigneeChanged.assigned', { new: to.name })
      return agent.id === to.id ? t('entry.assigneeChanged.taken', { name }) : t('entry.assigneeChanged.assigned.agent', { name, new: to.name })
    }
    if (!agent) return t('entry.assigneeChanged.passedOn', { old: from.name, new: to.name })
    if (agent.id === to.id) return t('entry.assigneeChanged.takenFrom', { name, old: from.name })
    return agent.id === from.id ? t('entry.assigneeChanged.passedOn.oneself', { name, new: to.name })
      : t('entry.assigneeChanged.passedOn.agent', { name, old: from.name, new: to.name })
  }
  const old = from?.name ?? ''
  const oneself = agent !== null && agent.id === from?.id
  switch (because) {
    case null:
    case undefined:
      if (!agent) break
      return oneself ? t('entry.assigneeChanged.left.oneself', { name }) : t('entry.assigneeChanged.left.agent', { name, old })
    case 'agent_deactivated':
      if (oneself) return t('entry.assigneeChanged.deactivated.oneself', { old })
      return agent ? t('entry.assigneeChanged.deactivated.agent', { name, old }) : t('entry.assigneeChanged.deactivated', { old })
    case 'customer_access_changed':
      if (!agent) break
      return t('entry.assigneeChanged.access.agent', { name, old })
    case 'ticket_moved':
      return t('entry.assigneeChanged.moved', { old })
  }
  // A maker or a reason not known here, as with a core newer than this page: nobody is said to have done it.
  return t('entry.assigneeChanged.left', { old })
}

/**
 * Whether a message received from `address` is of the ticket's requester, by the addresses they
 * have now. Others write on a ticket too, such as a colleague in copy.
 */
export function writtenByRequester(
  address: string, requester: WithAddresses | null | undefined,
): boolean {
  const wrote = address.toLowerCase()
  return requester?.addresses.some((a) => a.toLowerCase() === wrote) ?? false
}
