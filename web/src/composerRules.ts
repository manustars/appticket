// What the open ticket's composer writes, where a reply goes, and when it sends, apart from how it
// is drawn (Composer.tsx).
import type { DraftMode, TicketDetail } from './api/client'

/** What the agent's role lets them write: replies to requesters, internal notes. */
export interface MayWrite {
  reply: boolean
  note: boolean
}

/**
 * Whether a reply can be written: the ticket has a requester, or its customer key requesters, who
 * get the replies on its tickets without one; it is not closed; and the role allows it.
 */
export const replyPossible = (ticket: TicketDetail, mayWrite: MayWrite) =>
  mayWrite.reply && (Boolean(ticket.requester) || (ticket.key_requesters ?? []).length > 0) && ticket.state !== 'closed'

/** What the composer writes: the agent's pick when both are possible, else the one that is. */
export function composerMode(ticket: TicketDetail, picked: DraftMode | null, mayWrite: MayWrite): DraftMode {
  if (!replyPossible(ticket, mayWrite)) return 'note'
  if (!mayWrite.note) return 'reply'
  return picked ?? 'reply'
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
