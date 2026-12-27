import { useEffect, useLayoutEffect, useRef } from 'react'
import { shortcutOf, type KeyAlone } from './shortcuts'
import { openMenu } from './useMenu'

/** What takes the keys for itself: fields, lists to choose from, menus. */
const fields = 'input, textarea, select, [contenteditable]:not([contenteditable="false"]), '
  + '[role="textbox"], [role="combobox"], [role="listbox"], [role="menu"]'
/** What is open over the page: a dialog, or what a button of the page opens (useMenu.ts). */
const overPage = `dialog[open], [${openMenu}]`

/** Whether a key pressed alone is a shortcut now, and not of a field or of what is open. */
export const keysAreFree = (): boolean =>
  !document.activeElement?.closest(fields) && document.querySelector(overPage) === null

/**
 * Runs what `does` says for each key pressed alone, wherever on the page the keyboard is but in a
 * field, and while nothing is open over it. A key without anything to do now is left to the browser.
 */
export function useShortcuts(does: Partial<Record<KeyAlone, () => void>>): void {
  const latest = useRef(does)
  useLayoutEffect(() => {
    latest.current = does
  })
  useEffect(() => {
    const pressed = (e: KeyboardEvent) => {
      const key = shortcutOf(e)
      const run = key && latest.current[key]
      if (!run || !keysAreFree()) return
      // The key would else be typed in the field that takes the focus.
      e.preventDefault()
      run()
    }
    document.addEventListener('keydown', pressed)
    return () => document.removeEventListener('keydown', pressed)
  }, [])
}
