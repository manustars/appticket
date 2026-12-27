// The toast: a short line that names what just happened, with at most one action, floating at the
// bottom of the window (.toast in index.css). It goes after six seconds, not counting the time the
// pointer is on it or the keyboard is in it (toastClock.ts). Only a toast with an action can have the
// keyboard in it, and Escape sends that one away at once, while the keyboard is in it: a toast
// without an action listens to no key, since other screens have Escape for their own. When it goes
// from under the keyboard, by Escape or by its action, the keyboard is back where it came from. Its
// words are in a live region that is in the page from the start, so that screen readers say them when
// they come, and name its button, which is outside it. One toast at a time: a new one takes the place
// of the one shown, but for one whose action is about to be pressed, with the pointer moved onto it
// or the keyboard in it. That one is left until it is let go of or goes, and the latest of those come
// meanwhile then takes its place: a press meant for the one would else be of the other's button, or
// of whatever had the keyboard before.
import { Fragment, useCallback, useEffect, useRef, useState, type CSSProperties, type ReactNode } from 'react'
import { useI18n } from './i18n/context'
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
  const { t } = useI18n()
  const [toast, setToast] = useState<Shown | null>(null)
  const [clock, setClock] = useState<ToastClock | null>(null)
  // The pointer on the toast and the keyboard in it each hold it; it is released when neither does.
  // The clock is the one place that says whether it is held: the line stops by it (.held).
  const holds = useRef({ pointer: false, focus: false })
  const nextId = useRef(0)
  // The toast shown and the one that waits for it to be let go of, as known at once.
  const current = useRef<Shown | null>(null)
  const next = useRef<Shown | null>(null)
  // The toast the pointer has moved on, by its id: one that came under a pointer at rest is not in use.
  const movedOn = useRef<number | null>(null)
  const box = useRef<HTMLDivElement>(null)
  // What had the keyboard before it came into the toast.
  const cameFrom = useRef<HTMLElement | null>(null)

  // A toast that goes, or gives way to the next, while the keyboard is in it gives the keyboard
  // back, rather than leaving it nowhere.
  const giveBack = useCallback(() => {
    if (box.current?.contains(document.activeElement) && cameFrom.current?.isConnected) cameFrom.current.focus()
    cameFrom.current = null
  }, [])

  // Whether the pointer is on the toast: it was seen to come onto the box and is on it now. The
  // first alone would hold every later toast where the box, emptied under the pointer, is not told
  // that the pointer left, and the second alone stays true after a tap.
  const pointed = useCallback(() => holds.current.pointer && (box.current?.matches(':hover') ?? false), [])

  /** Puts `toast` in the place of the one shown, if any; with null, takes that away. */
  const put = useCallback((toast: Shown | null) => {
    giveBack()
    // The pointer holds it as it held the one it replaces. The keyboard does not: the button it was
    // on went with its toast. Without a toast, what the pointer's events said stays, for the box
    // stays in the page.
    const pointer = pointed()
    holds.current = { pointer: toast ? pointer : holds.current.pointer, focus: false }
    current.current = toast
    next.current = null
    setToast(toast)
    setClock(toast && shownAt(Date.now(), pointer))
  }, [giveBack, pointed])

  /** The toast shown goes, and the one that waited for it, if any, comes. */
  const dismiss = useCallback(() => put(next.current), [put])

  const show = useCallback((content: ToastContent) => {
    const toast = { ...content, id: ++nextId.current }
    const inUse = current.current?.action
      && ((movedOn.current === current.current.id && pointed()) || box.current?.contains(document.activeElement))
    if (inUse) next.current = toast
    else put(toast)
    return () => {
      if (next.current?.id === toast.id) next.current = null
      if (current.current?.id === toast.id) dismiss()
    }
  }, [dismiss, pointed, put])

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
    // The one waiting comes as this one is let go of, unless the keyboard is still on its button, as
    // in a window that is no longer the one in front.
    if (!pointer && !focus && next.current && !box.current?.contains(document.activeElement)) dismiss()
    else setClock((c) => c && (pointer || focus ? held(c, Date.now()) : released(c, Date.now())))
  }

  const action = toast?.action
  return (
    <ToastContext value={show}>
      {children}
      <div ref={box} className={!toast ? 'toast' : clock?.since === null ? 'toast shown held' : 'toast shown'}
        onPointerEnter={() => hold('pointer', true)} onPointerLeave={() => hold('pointer', false)}
        onPointerMove={(e) => {
          // Not a toast that comes under a pointer at rest, which a browser tells as a move.
          if (e.movementX !== 0 || e.movementY !== 0) movedOn.current = current.current?.id ?? null
        }}
        onFocus={(e) => {
          if (e.relatedTarget instanceof HTMLElement && !e.currentTarget.contains(e.relatedTarget)) {
            cameFrom.current = e.relatedTarget
          }
          hold('focus', true)
        }}
        onBlur={(e) => { if (!e.currentTarget.contains(e.relatedTarget)) hold('focus', false) }}
        onKeyDown={(e) => { if (e.key === 'Escape') dismiss() }}>
        {/* Drawn anew for each toast, so that one with the words of the one before is read out too. */}
        <span role="status">
          {toast && (
            <span key={toast.id}>
              {toast.message}
              {action && <span className="visually-hidden"> {t('toast.withButton', { action: action.label })}</span>}
            </span>
          )}
        </span>
        {toast && (
          <Fragment key={toast.id}>
            {action && (
              // The toast goes first, so that an action that moves the keyboard has the last word.
              <button type="button" onClick={() => { dismiss(); action.run() }}>{action.label}</button>
            )}
            <span className="toast-life" style={life} aria-hidden="true" />
          </Fragment>
        )}
      </div>
    </ToastContext>
  )
}
