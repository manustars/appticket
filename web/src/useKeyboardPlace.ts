// Where the keyboard goes on when the control it was on goes away: a form that closes, or a row that
// is drawn anew elsewhere; and in a form that stays open for the next of its kind.
import { useCallback, useEffect, useState } from 'react'

/**
 * Gives the function that, once a change is drawn, sends the keyboard to the first of the elements
 * with the ids given that is there. `from` is what was pressed, or the form it was in: while that is
 * still there nothing moves, nor when the agent has gone on to something else.
 */
export function useKeyboardPlace(): (from: Element, ...ids: string[]) => void {
  // A new one each time, so that going back to the same place counts too.
  const [place, setPlace] = useState<{ from: Element; ids: string[] } | null>(null)
  useEffect(() => {
    if (!place || place.from.isConnected) return
    if (document.activeElement && document.activeElement !== document.body) return
    place.ids.map((id) => document.getElementById(id)).find((element) => element !== null)?.focus()
  }, [place])
  return useCallback((from: Element, ...ids: string[]) => setPlace({ from, ids }), [])
}

/**
 * Sends the keyboard to the form's first input after what it asked for is done. `from` is where the
 * keyboard was when it was asked, the button or the field Enter was pressed in: nothing moves when
 * the agent has gone on to something else since, in the form or outside it.
 */
export function focusFirstInput(form: HTMLFormElement | null, from: Element | null) {
  const { activeElement } = document
  if (activeElement === document.body || activeElement === from) form?.querySelector('input')?.focus()
}
