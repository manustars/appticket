// The toast: a short line that names what just happened, with at most one action, floating at the
// bottom of the window (.toast in index.css). It goes after six seconds, not counting the time the
// pointer is on it or the keyboard is in it (toastClock.ts). Only a toast with an action can have
// the keyboard in it, and Escape sends that one away at once, while the keyboard is in it: a toast
// without an action listens to no key, since other screens have Escape for their own. When it goes
// from under the keyboard, by Escape or by its action, the keyboard is back where it came from.
// Its words are in a live region that is in the page from the start, so that screen readers say
// them when they come. One toast at a time: a new one takes the place of the one shown.
import { useCallback, useEffect, useRef, useState, type CSSProperties, type ReactNode } from 'react'
import { held, leftAt, released, shownAt, toastLife, type ToastClock } from './toastClock'
import { ToastContext, type ToastContent } from './toastContext'

interface Shown extends ToastContent {
  /** Tells one toast from the next, so that a new one starts its time and its bar again. */
  id: number
}

/** The line that drains while the toast's time runs out, as long as the toast lasts. */
const life = { '--toast-life': `${toastLife}ms` } as CSSProperties

/** Lets what is under it show toasts (useToast), and draws the one shown. */
export function Toasts({ children }: { children: ReactNode }) {
  const [toast, setToast] = useState<Shown | null>(null)
  const [clock, setClock] = useState<ToastClock | null>(null)
  // The pointer on the toast and the keyboard in it each hold it; it is released when neither does.
  // The clock is the one place that says whether it is held: the line stops by it (.held).
  const holds = useRef({ pointer: false, focus: false })
  const nextId = useRef(0)
  const box = useRef<HTMLDivElement>(null)
  // What had the keyboard before it came into the toast.
  const cameFrom = useRef<HTMLElement | null>(null)

  // A toast that goes, or gives way to the next, while the keyboard is in it gives the keyboard
  // back, rather than leaving it nowhere.
  const giveBack = useCallback(() => {
    if (box.current?.contains(document.activeElement) && cameFrom.current?.isConnected) cameFrom.current.focus()
    cameFrom.current = null
  }, [])

  const show = useCallback((content: ToastContent) => {
    giveBack()
    // What holds the toast it replaces holds it too, as far as something will let go of it later.
    // The pointer holds it if it was seen to come onto the box and is on it now: the first alone
    // would hold every later toast where the box, emptied under the pointer, is not told that the
    // pointer left, and the second alone stays true after a tap. The keyboard still in it, when
    // there was nowhere to give it back to, is on the action's button, which stays only if this
    // toast has an action: a button that goes with its toast is not heard to lose the keyboard.
    const pointer = holds.current.pointer && (box.current?.matches(':hover') ?? false)
    const focus = content.action !== undefined && (box.current?.contains(document.activeElement) ?? false)
    holds.current = { pointer, focus }
    nextId.current += 1
    setToast({ ...content, id: nextId.current })
    setClock(shownAt(Date.now(), pointer || focus))
  }, [giveBack])

  const dismiss = useCallback(() => {
    giveBack()
    // The keyboard holds no toast that is gone. What the pointer's events said stays, for the box
    // stays in the page: the next toast asks whether the pointer is still on it.
    holds.current.focus = false
    setToast(null)
    setClock(null)
  }, [giveBack])

  // The toast goes when its clock says so; a clock that is held sets no timer. The timer is what
  // sends it away, not the end of the bar's animation, which whoever asked for less motion has not.
  useEffect(() => {
    if (!clock || clock.since === null) return
    const timer = window.setTimeout(dismiss, leftAt(clock, Date.now()))
    return () => window.clearTimeout(timer)
  }, [clock, dismiss])

  function hold(by: 'pointer' | 'focus', on: boolean) {
    holds.current[by] = on
    const { pointer, focus } = holds.current
    setClock((c) => c && (pointer || focus ? held(c, Date.now()) : released(c, Date.now())))
  }

  const action = toast?.action
  return (
    <ToastContext value={show}>
      {children}
      <div ref={box} className={!toast ? 'toast' : clock?.since === null ? 'toast shown held' : 'toast shown'}
        onPointerEnter={() => hold('pointer', true)} onPointerLeave={() => hold('pointer', false)}
        onFocus={(e) => {
          if (e.relatedTarget instanceof HTMLElement && !e.currentTarget.contains(e.relatedTarget)) {
            cameFrom.current = e.relatedTarget
          }
          hold('focus', true)
        }}
        onBlur={(e) => { if (!e.currentTarget.contains(e.relatedTarget)) hold('focus', false) }}
        onKeyDown={(e) => { if (e.key === 'Escape') dismiss() }}>
        <span role="status">{toast?.message}</span>
        {action && (
          // The toast goes first, so that an action that moves the keyboard has the last word.
          <button type="button" onClick={() => { dismiss(); action.run() }}>{action.label}</button>
        )}
        {toast && <span key={toast.id} className="toast-life" style={life} aria-hidden="true" />}
      </div>
    </ToastContext>
  )
}
