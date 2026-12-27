// The place in the open dialog (Dialog.tsx) for what the page must say meanwhile: a modal dialog
// puts the page out of reach and out of a screen reader's hearing, and the warnings before the
// session ends (SessionWarnings.tsx) are drawn there instead.
import { useSyncExternalStore } from 'react'

let slot: HTMLElement | null = null
const watchers = new Set<() => void>()

/** The ref of the open dialog's place; null as it goes. */
export function setDialogSlot(element: HTMLElement | null) {
  slot = element
  for (const changed of watchers) changed()
}

function watch(onChange: () => void) {
  watchers.add(onChange)
  return () => watchers.delete(onChange)
}

/** The open dialog's place; null while none is open. */
export const useDialogSlot = () => useSyncExternalStore(watch, () => slot)
