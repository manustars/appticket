import { useEffect, useId, useRef, useState, type FocusEvent } from 'react'

/** The attribute of a menu's `wrapper` while it is open, for who asks whether any is (useShortcuts.ts). */
export const openMenu = 'data-menu-open'

/**
 * What a button opens over the page under it: a view's add-ons, the agent's own menu. It opens and
 * closes with its button; it closes on Escape, the focus going back to the button, on a click
 * elsewhere and when the focus leaves it. `wrapper` and `onBlur` go on the element that holds the
 * button and what it opens, `button` on the button, `id` on what it opens.
 */
export function useMenu() {
  const [open, setOpen] = useState(false)
  const wrapper = useRef<HTMLDivElement>(null)
  const button = useRef<HTMLButtonElement>(null)
  const id = useId()

  useEffect(() => {
    if (!open) return
    const holder = wrapper.current
    holder?.setAttribute(openMenu, '')
    const outside = (e: MouseEvent) => {
      if (!wrapper.current?.contains(e.target as Node)) setOpen(false)
    }
    const escape = (e: KeyboardEvent) => {
      if (e.key !== 'Escape') return
      setOpen(false)
      button.current?.focus()
    }
    document.addEventListener('mousedown', outside)
    document.addEventListener('keydown', escape)
    return () => {
      holder?.removeAttribute(openMenu)
      document.removeEventListener('mousedown', outside)
      document.removeEventListener('keydown', escape)
    }
  }, [open])

  return {
    open,
    wrapper,
    button,
    id,
    toggle: () => setOpen(!open),
    /** After a choice: closed, the focus back on the button. */
    close: () => {
      setOpen(false)
      button.current?.focus()
    },
    // A click on something in it that takes no focus (words, a choice that cannot be made) moves
    // the focus nowhere, and it stays open; a click elsewhere closes it above.
    onBlur: (e: FocusEvent) => {
      const next = e.relatedTarget
      if (next && !wrapper.current?.contains(next)) setOpen(false)
    },
  }
}
