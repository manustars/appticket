// Showing a toast from any screen (Toast.tsx draws it).
import { createContext, useContext } from 'react'

export interface ToastContent {
  /** What happened, in a sentence. */
  message: string
  /**
   * The one thing that can be done about it, such as undoing it. It goes with the toast: what it
   * does must also be possible from the page, for whoever does not reach it in time.
   */
  action?: { label: string; run: () => void }
}

/**
 * Shows a toast in place of the one shown, if any, or after it while that one's action is under the
 * pointer or has the keyboard. Gives what takes it away before its time, when it no longer holds.
 */
export type ShowToast = (toast: ToastContent) => () => void

export const ToastContext = createContext<ShowToast | null>(null)

/** The function that shows a toast; only under <Toasts>. */
export function useToast(): ShowToast {
  const show = useContext(ToastContext)
  if (!show) throw new Error('useToast is used outside <Toasts>')
  return show
}
