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
  /**
   * A refusal keeps its whole time once shown; what yields is shown only once the others had theirs
   * (toastLine.ts).
   */
  rank?: 'refusal' | 'yields'
}

/** Shows a toast, at once or after the one shown (toastLine.ts). */
export type ShowToast = (toast: ToastContent) => void

export const ToastContext = createContext<ShowToast | null>(null)

/** The function that shows a toast; only under <Toasts>. */
export function useToast(): ShowToast {
  const show = useContext(ToastContext)
  if (!show) throw new Error('useToast is used outside <Toasts>')
  return show
}
