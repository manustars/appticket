// What opens over the whole page and holds the keyboard until it is closed (.dialog in index.css):
// the panel that finds things, the list of the shortcuts and the panel of a new ticket.
import { useCallback, useEffect, useLayoutEffect, useRef, type ReactNode, type RefObject } from 'react'
import { setDialogSlot } from './dialogSlot'

/** What takes the keyboard. */
const control = ':is(a[href], input, button, select, textarea, [tabindex]):not(:disabled, [tabindex="-1"])'

interface Props {
  /** Its name, for screen readers. */
  label: string
  className?: string
  /** Asked to close: false when it stays open, as when what is typed in it would be lost. */
  onClose: () => boolean | void
  /**
   * What takes the focus back when it closes, if what had it is gone, as an entry of a menu that
   * closed under it.
   */
  fallback: RefObject<HTMLElement | null>
  children: ReactNode
}

/**
 * What puts the caret, or the words selected, back where they are now in the field that has the
 * focus: a browser gives that field the focus back with its caret at the start.
 */
function keepCaret(): () => void {
  const field = document.activeElement
  if (!(field instanceof HTMLTextAreaElement || field instanceof HTMLInputElement)) return () => {}
  const { selectionStart: start, selectionEnd: end, selectionDirection: direction } = field
  // A checkbox, or an address's field, has none to say.
  if (start === null) return () => {}
  return () => { if (document.activeElement === field) field.setSelectionRange(start, end, direction ?? undefined) }
}

/**
 * Open while it is drawn. The browser keeps the page under it out of reach and gives the focus back
 * to what had it, with a text's caret where it was; Escape and a press outside it ask to close it.
 */
export function Dialog({ label, className = '', onClose, fallback, children }: Props) {
  const box = useRef<HTMLDialogElement>(null)
  const warnings = useRef<HTMLDivElement>(null)
  /** What had the keyboard last in it. */
  const lastFocused = useRef<HTMLElement | null>(null)

  // Closed before it leaves the page, which is when the browser gives the focus back.
  useLayoutEffect(() => {
    const dialog = box.current
    const instead = fallback.current
    const putCaretBack = keepCaret()
    dialog?.showModal()
    return () => {
      dialog?.close()
      putCaretBack()
      const holds = document.activeElement
      if (!holds || holds === document.body || dialog?.contains(holds)) instead?.focus()
    }
  }, [fallback])

  // Listened to on the element, and not through React, which gives what is drawn in the dialog's slot
  // (dialogSlot.ts) to the page that draws it.
  useEffect(() => {
    const dialog = box.current
    const slot = warnings.current
    if (!dialog || !slot) return
    const controls = () => [...dialog.querySelectorAll<HTMLElement>(control)].filter((one) => one.getClientRects().length > 0)

    // From the last control Tab would go on to the browser's own.
    const keepInside = (e: globalThis.KeyboardEvent) => {
      if (e.key !== 'Tab') return
      const all = controls()
      const at = all.findIndex((one) => one === document.activeElement)
      const last = all.length - 1
      if (at > 0 && at < last) return
      if (at === (e.shiftKey ? last : 0) && last > 0) return
      e.preventDefault()
      all[e.shiftKey ? last : 0]?.focus()
    }

    const pressed = (e: globalThis.MouseEvent) => {
      if (e.target === dialog) {
        // On the page behind, which is the dialog's own box: its content fills the rest.
        e.preventDefault()
        onClose()
      } else if (e.target instanceof Element && !e.target.closest(control)) {
        // On words, which would take the focus from the control that has it.
        e.preventDefault()
      }
    }

    // A warning answered goes, with the button that had the focus.
    const answered = new MutationObserver(() => {
      if (document.activeElement === document.body) controls()[0]?.focus()
    })
    dialog.addEventListener('keydown', keepInside)
    dialog.addEventListener('mousedown', pressed)
    answered.observe(slot, { childList: true, subtree: true, attributes: true })
    return () => {
      dialog.removeEventListener('keydown', keepInside)
      dialog.removeEventListener('mousedown', pressed)
      answered.disconnect()
    }
  }, [onClose])

  const slotted = useCallback((element: HTMLDivElement | null) => {
    warnings.current = element
    setDialogSlot(element)
  }, [])

  return (
    <dialog ref={box} className={`dialog ${className}`} aria-label={label}
      // Escape: closed by the closing above, at once, where the browser would say so only later.
      onCancel={(e) => {
        // One that cannot be held back is followed by the browser's own closing, below.
        if (!e.cancelable) return
        e.preventDefault()
        onClose()
      }}
      // A browser may close it all the same without asking; not after the closing above, when it may
      // be open again.
      onClose={() => {
        const dialog = box.current
        if (dialog?.open || onClose() !== false) return
        const had = lastFocused.current
        dialog?.showModal()
        had?.focus()
      }}
      onFocus={(e) => { lastFocused.current = e.target }}>
      <div ref={slotted} />
      <div className="dialog-content">{children}</div>
    </dialog>
  )
}
