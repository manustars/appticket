// Where the keyboard goes on when the control it was on goes away: a form that closes, or a row that
// is drawn anew elsewhere; and in a form that stays open for the next of its kind.
import { useCallback, useEffect, useState } from 'react'

/**
 * Gives the function that sends the keyboard to the first of the elements with the ids given that
 * is there once the change is drawn. It does nothing when the keyboard is on something by then, as
 * when the agent has gone on to something else.
 */
export function useKeyboardPlace(): (...ids: string[]) => void {
  // A new list each time, so that going back to the same place counts too.
  const [place, setPlace] = useState<string[]>([])
  useEffect(() => {
    if (document.activeElement && document.activeElement !== document.body) return
    place.map((id) => document.getElementById(id)).find((element) => element !== null)?.focus()
  }, [place])
  return useCallback((...ids: string[]) => setPlace(ids), [])
}

/** Sends the keyboard back to the form's first input, unless the agent has gone on to something outside it. */
export function focusFirstInput(form: HTMLFormElement) {
  const { activeElement } = document
  if (activeElement === document.body || form.contains(activeElement)) form.querySelector('input')?.focus()
}
