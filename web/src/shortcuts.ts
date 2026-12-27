// The keyboard shortcuts, as "Show the keyboard shortcuts" lists them (Find.tsx), and which key
// pressed alone is one. A new shortcut is one entry here; what it does is with the part of the
// screen it acts on, which hears a key pressed alone through useShortcuts.ts.
import { isMac } from './findRules'
import type { Key } from './i18n/catalog'

interface Shortcut {
  /** Each key, or keys pressed together, that does it, named as on the keyboard. */
  keys: readonly Key[]
  does: Key
}

/** The key that opens the panel, as this computer has it. */
export const findKey = () => (isMac() ? 'find.key.mac' : 'find.key')

/** The shortcuts, by where they hold. */
export const shortcuts = () => [
  {
    where: 'shortcuts.everywhere',
    list: [{ keys: [findKey()], does: 'find.label' }, { keys: ['key.question'], does: 'find.shortcuts' }],
  },
  {
    where: 'shortcuts.onBench',
    list: [
      { keys: ['key.j'], does: 'shortcuts.next' },
      { keys: ['key.k'], does: 'shortcuts.previous' },
      { keys: ['key.r'], does: 'shortcuts.reply' },
      { keys: ['key.n'], does: 'shortcuts.note' },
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

/** The shortcuts that are a key pressed alone. */
const alone = ['j', 'k', 'r', 'n', '?'] as const
export type KeyAlone = (typeof alone)[number]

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
  return alone.find((one) => one === key) ?? null
}
