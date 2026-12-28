// The two changes of a ticket that can be undone, its state and its assignee: who may make them,
// what undoing one puts back, whether the ticket is still as the change left it, and how the core is
// asked for one, by the ticket's page (TicketView.tsx) and by Undo (useUndo.ts) alike.
import { setAssignee, setState, type StateChange, type TicketDetail, type TicketState } from './api/client'
import type { Session } from './session'
import { sameReason } from './waitingWords'

/** Whose a ticket is, by id and name; null for nobody. */
export type Assignee = { id: string; name: string } | null

/** A change of state, as the core is asked for it, or of assignee. */
export type Change = { state: StateChange } | { assignee: Assignee }

/** Asks the core for `change` on the ticket. */
export const send = (number: number, change: Change): Promise<void> =>
  ('state' in change ? setState(number, change.state) : setAssignee(number, change.assignee?.id ?? null))

/** Whether a ticket goes on waiting from one state to the other: only what it waits for can change. */
export const goesOnWaiting = (from: TicketState, to: TicketState): boolean => from === 'waiting' && to === 'waiting'

/** What a ticket has of what these changes change. */
export type Standing = Pick<TicketDetail, 'state' | 'waiting_reason' | 'agreed_date' | 'agreed_date_reached' | 'turn_since' | 'assignee'>

/**
 * Whether the agent may make `to` the assignee of a ticket that has `now` (each by id, null for
 * nobody). Taking the ticket, or giving back one's own, is working on it; anything else is
 * assigning it to others.
 */
export function mayAssign(to: string | null, now: string | null, { agent, can }: { agent: { id: string }; can: Session['can'] }): boolean {
  const own = to === null ? now === null || now === agent.id : to === agent.id
  return can(own ? 'tickets.work' : 'tickets.assign')
}

/** Whether the ticket has what `change` asks for. */
const has = (ticket: Standing, change: Change): boolean => ('state' in change
  ? ticket.state === change.state.state && sameReason(ticket, change.state)
  : (ticket.assignee?.id ?? null) === (change.assignee?.id ?? null))

/**
 * The change that puts back what the ticket had `before` this one, or null where there is none to
 * offer: closing is final, a ticket reopened is resolved again only with its solution, an assignee can
 * be one the agent's role does not let them put back, as who only works tickets and took one from
 * another agent, what the ticket had already, by somebody else's change, was not changed, and a ticket
 * waits again for no day that has passed.
 */
export function undoOf(change: Change, before: Standing, session: Parameters<typeof mayAssign>[2]): Change | null {
  if (has(before, change)) return null
  if ('state' in change) {
    if (change.state.state === 'closed' || before.state === 'resolved' || before.agreed_date_reached === 'passed') return null
    const { state, waiting_reason = null, agreed_date = null } = before
    const back = { state, waiting_reason, agreed_date }
    // From one reason to another the ticket waits all along: a message that reopens it meanwhile is
    // not to be undone with it.
    return { state: goesOnWaiting(change.state.state, state) ? { ...back, only_if_waiting: true } : back }
  }
  const to = before.assignee ?? null
  return mayAssign(to?.id ?? null, change.assignee?.id ?? null, session) ? { assignee: to } : null
}

/** What a change left on the ticket. */
export interface Left {
  change: Change
  /** Since when the turn the change began is on; null when not known. */
  turnSince: string | null
}

/** What `change` left, by the ticket as `read` after it: null where that failed. */
export const leftBy = (change: Change, read: Standing | null): Left =>
  ({ change, turnSince: read && has(read, change) ? read.turn_since : null })

/**
 * Whether `now` the ticket is still as the change left it, so that undoing it takes back nothing
 * that somebody else did since. A state is not when its turn began again, as when the ticket was
 * reopened and resolved again, or its requester wrote.
 */
export const stillAsLeft = ({ change, turnSince }: Left, now: Standing): boolean =>
  has(now, change) && ('assignee' in change || turnSince === null || turnSince === now.turn_since)
