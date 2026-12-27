// The keyboard shortcuts, as "Show the keyboard shortcuts" lists them (Find.tsx). A new shortcut is
// one entry here; what it does is with the part of the screen it acts on.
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
  { where: 'shortcuts.everywhere', list: [{ keys: [findKey()], does: 'find.label' }] },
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
