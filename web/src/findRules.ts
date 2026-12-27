// The panel that finds things and runs commands (Find.tsx), in its parts that draw nothing: the
// actions an agent is offered, what a typed text finds among them and asks the core for, and how
// the keys move among the options.
import type { Key } from './i18n/catalog'
import type { Session } from './session'

/** What the panel does besides going to a section. */
export type Action = 'newTicket' | 'mine' | 'unassigned' | 'everyones' | 'theme' | 'shortcuts'

/** The actions `session` may run, in their order. */
export function actionsFor(session: Pick<Session, 'can'>): Action[] {
  return [
    // As the bench's own button for it.
    ...(session.can('tickets.open') ? ['newTicket' as const] : []),
    'mine', 'unassigned', 'everyones', 'theme', 'shortcuts',
  ]
}

/** Each action's name, and where or how it is done; `theme` is the one it changes to. */
export const actionWords = (theme: 'light' | 'dark') => ({
  newTicket: { title: 'tickets.new', about: 'find.newTicket.about' },
  mine: { title: 'find.mine', about: 'find.whose.about' },
  unassigned: { title: 'find.unassigned', about: 'find.whose.about' },
  everyones: { title: 'find.everyones', about: 'find.whose.about' },
  theme: { title: theme === 'dark' ? 'find.toDark' : 'find.toLight', about: 'find.theme.about' },
  shortcuts: { title: 'find.shortcuts', about: 'find.shortcuts.about' },
} as const satisfies Record<Action, { title: Key; about: Key }>)

/** The words of a text, without case, accents or signs. */
const wordsOf = (text: string) => text.normalize('NFD').replace(/[\p{M}'’]/gu, '').toLowerCase()
  .split(/[^\p{L}\p{N}]+/u).filter(Boolean)

/** Whether each word of `text` starts one of `words`; an empty text finds everything, signs alone nothing. */
export function matches(text: string, words: string): boolean {
  const typed = wordsOf(text)
  if (typed.length === 0) return text.trim() === ''
  const among = wordsOf(words)
  return typed.every((word) => among.some((one) => one.startsWith(word)))
}

/** The fewest characters looked for: nearly everything has any one letter. */
const fewest = 2

/**
 * What `text` asks the core for: the ticket of a `number`, written "#123" or "123", and the tickets,
 * assets and requesters with the `words`. "#123" can only be a ticket; "123" can also be in a name.
 */
export function searchFor(text: string): { number: number | null; words: string | null } {
  const words = text.trim()
  const digits = /^#?\s*(\d+)$/.exec(words)?.[1]
  const number = digits !== undefined && Number.isSafeInteger(Number(digits)) ? Number(digits) : null
  const onlyNumber = number !== null && words.startsWith('#')
  return { number, words: words.length < fewest || onlyNumber ? null : words }
}

/**
 * The option Enter runs before the agent moves to another: the first of the first group that has
 * any, once the groups before it are `known`; none until then, so that it never changes under Enter
 * as results come.
 */
export function firstSure(groups: readonly { ids: readonly string[]; known: boolean }[]): string | null {
  for (const { ids, known } of groups) {
    if (ids.length > 0) return ids[0]
    if (!known) return null
  }
  return null
}

/** The option after the one the keys are on, or before it (`by` -1), going round the ends. */
export function moved(ids: readonly string[], from: string | null, by: 1 | -1): string | null {
  if (ids.length === 0) return null
  const at = from === null ? -1 : ids.indexOf(from)
  if (at < 0) return by === 1 ? ids[0] : ids[ids.length - 1]
  return ids[(at + by + ids.length) % ids.length]
}

/** Whether the computer is an Apple one, whose shortcuts are with Command and not with Ctrl. */
export const isMac = () => /mac|iphone|ipad/i.test(navigator.platform)

/**
 * Whether a key pressed anywhere opens the panel, or closes it: Ctrl K, or Command K on a Mac,
 * where Ctrl K is the system's in every field. Not while a word is still being composed.
 */
export const isFindKey = (
  event: Pick<KeyboardEvent, 'key' | 'ctrlKey' | 'metaKey' | 'altKey' | 'shiftKey' | 'isComposing'>, mac: boolean,
) => event.key.toLowerCase() === 'k' && (mac ? event.metaKey && !event.ctrlKey : event.ctrlKey && !event.metaKey)
  && !event.altKey && !event.shiftKey && !event.isComposing
