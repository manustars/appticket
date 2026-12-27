// The keyboard shortcuts, as "Show the keyboard shortcuts" lists them (Find.tsx), and which key
// pressed alone is one. A new shortcut is an entry in the list below; one that is a key pressed alone
// has its key in `keysAlone` first, by which the list names it and useShortcuts.ts hears it. What it
// does is with the part of the screen it acts on.
import { isMac } from './findRules'
import type { Key } from './i18n/catalog'

interface Shortcut {
  /** Each key, or keys pressed together, that does it, named as on the keyboard. */
  keys: readonly Key[]
  does: Key
}

/** The shortcuts that are a key pressed alone, by what is typed, with their names in the list. */
export const keysAlone = {
  j: 'key.j', k: 'key.k', r: 'key.r', n: 'key.n', '?': 'key.question',
} as const satisfies Record<string, Key>
export type KeyAlone = keyof typeof keysAlone

/** The key that opens the panel, as this computer has it. */
export const findKey = () => (isMac() ? 'find.key.mac' : 'find.key')

/** The shortcuts, by where they hold. */
export const shortcuts = () => [
  {
    where: 'shortcuts.everywhere',
    list: [{ keys: [findKey()], does: 'find.label' }, { keys: [keysAlone['?']], does: 'find.shortcuts' }],
  },
  {
    where: 'shortcuts.onBench',
    list: [
      { keys: [keysAlone.j], does: 'shortcuts.next' },
      { keys: [keysAlone.k], does: 'shortcuts.previous' },
      { keys: [keysAlone.r], does: 'shortcuts.reply' },
      { keys: [keysAlone.n], does: 'shortcuts.note' },
    ],
  },
  {
    where: 'shortcuts.inPanel',
    list: [
      { keys: ['key.up', 'key.down'], does: 'shortcuts.move' },
      { keys: ['key.enter'], does: 'shortcuts.run' },
      { keys: ['key.escape'], does: 'shortcuts.close' },
    ],
  },
  { where: 'shortcuts.inComposer', list: [{ keys: ['composer.sendKey'], does: 'shortcuts.send' }] },
] as const satisfies readonly { where: Key; list: readonly Shortcut[] }[]

/**
 * The shortcut a key pressed alone is, or null. With Ctrl, Alt or Command it is the browser's or the
 * system's, and so is a letter with Shift; "?" is by what is typed, as many keyboards have it with
 * Shift. Not a key held down, which would run through the tickets, nor one of a word still being
 * composed, nor one that something on the page has answered.
 */
export function shortcutOf(event: Pick<KeyboardEvent,
  'key' | 'ctrlKey' | 'metaKey' | 'altKey' | 'shiftKey' | 'repeat' | 'isComposing' | 'defaultPrevented'>): KeyAlone | null {
  if (event.ctrlKey || event.metaKey || event.altKey || event.repeat || event.isComposing || event.defaultPrevented) return null
  const key = event.key.toLowerCase()
  if (event.shiftKey && key !== '?') return null
  return Object.hasOwn(keysAlone, key) ? (key as KeyAlone) : null
}
