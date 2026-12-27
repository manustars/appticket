// What opens over the whole page and holds the keyboard until it is closed (.dialog in index.css):
// the panel that finds things and the list of the shortcuts.
import { useLayoutEffect, useRef, type KeyboardEvent, type ReactNode, type RefObject } from 'react'

interface Props {
  /** Its name, for screen readers. */
  label: string
  className?: string
  onClose: () => void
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

  // From the last control Tab would go on to the browser's own.
  const keepInside = (e: KeyboardEvent) => {
    if (e.key !== 'Tab') return
    const controls = box.current?.querySelectorAll<HTMLElement>('input, button')
    if (!controls?.length) return
    const [first, last] = [controls[0], controls[controls.length - 1]]
    if (document.activeElement !== (e.shiftKey ? first : last)) return
    e.preventDefault()
    ;(e.shiftKey ? last : first).focus()
  }

  return (
    <dialog ref={box} className={`dialog ${className}`} aria-label={label} onKeyDown={keepInside}
      // Escape: closed by the closing above, at once, where the browser would say so only later.
      onCancel={(e) => { e.preventDefault(); onClose() }}
      // A browser may close it all the same without asking; not after the closing above, when it may
      // be open again.
      onClose={() => { if (!box.current?.open) onClose() }}
      onMouseDown={(e) => {
        // On the page behind, which is the dialog's own box: its content fills the rest.
        if (e.target !== e.currentTarget) return
        e.preventDefault()
        onClose()
      }}>
      <div className="dialog-content">{children}</div>
    </dialog>
  )
}
