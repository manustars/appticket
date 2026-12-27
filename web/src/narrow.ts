import { useSyncExternalStore } from 'react'

/** The window is too narrow for the queue and the ticket side by side (index.css). */
const narrowWindow = '(width < 900px)'

/** Whether one column of the bench shows at a time, now. */
export const isNarrow = () => window.matchMedia(narrowWindow).matches

function onNarrowChange(onChange: () => void) {
  const media = window.matchMedia(narrowWindow)
  media.addEventListener('change', onChange)
  return () => media.removeEventListener('change', onChange)
}

/** Whether one column of the bench shows at a time. */
export const useNarrow = (): boolean => useSyncExternalStore(onNarrowChange, isNarrow)
