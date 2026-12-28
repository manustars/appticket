// What the open ticket's composer writes, where a reply goes, and when it sends, apart from how it
// is drawn (Composer.tsx).
import type { DraftMode, TicketDetail, TicketState } from './api/client'

/** What the agent's role lets them write: replies to requesters, internal notes. */
export interface MayWrite {
  reply: boolean
  note: boolean
}

/** Whether the ticket has a requester with an address: one who departed can be left with none. */
const requesterReachable = ({ requester }: Pick<TicketDetail, 'requester'>) => Boolean(requester) && requester!.addresses.length > 0

/**
 * Who a reply on the ticket reaches: its requester or, on a ticket without one, the key requesters of
 * its customer. Null when there is nobody to reply to, and while the help desk sends no mail.
 */
function replyReaches(ticket: Pick<TicketDetail, 'requester' | 'key_requesters' | 'can_send_mail'>): 'requester' | 'keyRequesters' | null {
  if (!ticket.can_send_mail) return null
  if (ticket.requester) return requesterReachable(ticket) ? 'requester' : null
  return (ticket.key_requesters ?? []).length > 0 ? 'keyRequesters' : null
}

/** Whether a reply can be written: it reaches somebody, the ticket is not closed, and the role allows it. */
export const replyPossible = (ticket: TicketDetail, mayWrite: MayWrite) =>
  mayWrite.reply && ticket.state !== 'closed' && replyReaches(ticket) !== null

/** Whether the ticket is still to be resolved. */
const unresolved = ({ state }: Pick<TicketDetail, 'state'>) => state === 'open' || state === 'waiting'

/**
 * How the solution a ticket is resolved with is written, as the core asks for it: a reply to its
 * requester, or an internal note where there is nobody to reply to or the help desk sends no mail.
 */
export const solutionMode = (ticket: Pick<TicketDetail, 'requester' | 'key_requesters' | 'can_send_mail'>): DraftMode =>
  (replyReaches(ticket) === 'requester' ? 'reply' : 'note')

/**
 * What keeps the agent from resolving the ticket: the permission to work tickets, the one to reply, or
 * notes on a parent, which are for who has access to all customers. Null when nothing does.
 */
export type CannotResolve = 'work' | 'reply' | 'parentNote'
export function whyNotResolve(ticket: TicketDetail, works: boolean, mayWrite: MayWrite): CannotResolve | null {
  if (!unresolved(ticket)) return null
  if (!works) return 'work'
  if (solutionMode(ticket) === 'reply') return mayWrite.reply ? null : 'reply'
  return mayWrite.note ? null : 'parentNote'
}

/**
 * The states what is written can send the ticket to. Closed is left out on purpose: closing is final
 * and goes through the state control and its confirmation. A note leaves the ticket as it is, but for
 * the one that is its solution: null is that it does.
 */
export function thenStates(ticket: TicketDetail, mode: DraftMode, mayResolve: boolean): (TicketState | null)[] {
  if (mode === 'reply') return mayResolve || ticket.state === 'resolved' ? ['open', 'waiting', 'resolved'] : ['open', 'waiting']
  return mayResolve && unresolved(ticket) && solutionMode(ticket) === 'note' ? [null, 'resolved'] : [null]
}

/** The state chosen when it is one of `offered`, else the one there is until the agent chooses. */
export const thenOf = (chosen: TicketState | null, offered: readonly (TicketState | null)[]): TicketState | null =>
  (offered.includes(chosen) ? chosen : offered.includes(null) ? null : 'waiting')

/**
 * What the composer says while the ticket is to be resolved: that the solution is needed, and who gets
 * it; or, in a note on a ticket whose requester can be replied to, that the note is not one. Where the
 * help desk sends no mail, it says that the requester does not get the note.
 */
export function solutionNotice(ticket: TicketDetail, mode: DraftMode, chosen: TicketState | null):
'reply' | 'keyRequesters' | 'note' | 'notInNote' | 'noteWithoutMail' | null {
  if (chosen !== 'resolved' || !unresolved(ticket)) return null
  if (solutionMode(ticket) === 'reply') return mode === 'reply' ? 'reply' : 'notInNote'
  if (mode === 'reply') return 'keyRequesters'
  return !ticket.can_send_mail && requesterReachable(ticket) ? 'noteWithoutMail' : 'note'
}

/**
 * What the text in the composer is, once edited to `body` while the composer writes `mode`: what it was
 * begun as (`was`), or a note once anything of it is written in one. Null while there is no text.
 */
export function writtenAs(was: DraftMode | null, mode: DraftMode, body: string): DraftMode | null {
  if (body.trim() === '') return null
  return mode === 'note' ? 'note' : (was ?? mode)
}

/**
 * Whether the composer writes a reply with a text that is an internal note, whichever way it came to:
 * it says so until the text is sent, emptied or in a note again.
 */
export const noteInReply = (mode: DraftMode, written: DraftMode | null): boolean => mode === 'reply' && written === 'note'

/**
 * Whether a text begun as a reply is in a note because the help desk sends no mail: the composer says
 * so until it is edited there, as it was meant for the requester.
 */
export const replyInNote = (ticket: Pick<TicketDetail, 'can_send_mail'>, mode: DraftMode, written: DraftMode | null): boolean =>
  !ticket.can_send_mail && mode === 'note' && written === 'reply'

/** The draft kept of the text: a note in a reply stays a note, so that it is never read back as a reply. */
export const draftOf = (mode: DraftMode, written: DraftMode | null, body: string): { mode: DraftMode; body: string } =>
  ({ mode: noteInReply(mode, written) ? 'note' : mode, body })

/**
 * What the composer writes: the agent's pick when both are possible, else the one that is. Until they
 * pick, a text goes on as what it was `written` as, also when the other becomes possible meanwhile.
 */
export function composerMode(ticket: TicketDetail, picked: DraftMode | null, mayWrite: MayWrite, written: DraftMode | null = null): DraftMode {
  if (!replyPossible(ticket, mayWrite)) return 'note'
  if (!mayWrite.note) return 'reply'
  return picked ?? written ?? 'reply'
}

/**
 * Where a reply goes: the address the requester last wrote from on the ticket; else the one the
 * agent picks here, or picked for the last reply, while it is still theirs; else their only one.
 * Null while an agent still has to pick.
 */
export function replyTo(requester: TicketDetail['requester'], picked: string | null): string | null {
  if (!requester) return null
  if (requester.reply_to) return requester.reply_to
  if (picked && requester.addresses.includes(picked)) return picked
  if (requester.last_picked) return requester.last_picked
  return requester.addresses.length === 1 ? requester.addresses[0] : null
}

/**
 * Whether a key pressed in the composer sends: Ctrl Enter, or Command Enter on a Mac. Not while it
 * is held down, which would try again and again, nor while a word is still being composed.
 */
export const isSendKey = (event: Pick<KeyboardEvent, 'key' | 'ctrlKey' | 'metaKey' | 'altKey' | 'shiftKey' | 'repeat' | 'isComposing'>) =>
  event.key === 'Enter' && (event.ctrlKey || event.metaKey) && !event.altKey && !event.shiftKey
  && !event.repeat && !event.isComposing

/**
 * Whether the composer's text can go: there is some, a reply has an address to go to, and it is not
 * on its way already. What the ticket is to wait for is never missing: a reply that leaves it
 * waiting makes it wait for the customer.
 */
export const canSend = ({ sending, body, mode, addressed }: {
  sending: boolean
  body: string
  mode: DraftMode
  addressed: boolean
}) => !sending && body.trim() !== '' && (mode === 'note' || addressed)
