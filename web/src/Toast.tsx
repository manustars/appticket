// The toast: a short line that names what just happened, with at most one action, floating at the
// bottom of the window (.toast in index.css). It goes after six seconds, not counting the time the
// pointer is on it or the keyboard is in it (toastClock.ts). Only a toast with an action can have the
// keyboard in it, and Escape sends that one away at once, while the keyboard is in it: a toast
// without an action listens to no key, since other screens have Escape for their own. When it goes
// from under the keyboard, by Escape or by its action, the keyboard is back where it came from. Its
// words are in a live region that is in the page from the start, so that screen readers say them when
// they come, and name its button, which is outside it. One toast at a time; which one, and what waits
// behind it, is toastLine.ts's to say: a toast is not replaced while its action is about to be
// pressed, with the pointer moved onto it or the keyboard in it, as the press would else be of the
// next one's button, or of whatever had the keyboard before.
import { Fragment, useCallback, useEffect, useRef, useState, type CSSProperties, type ReactNode } from 'react'
import { useI18n } from './i18n/context'
import { held, leftAt, released, shownAt, toastLife, type ToastClock } from './toastClock'
import { ToastContext, type ToastContent } from './toastContext'
import { come, gone, letGo, type Line } from './toastLine'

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
  // The toast shown and those that wait, as known at once.
  const line = useRef<Line<Shown>>({ shown: null, waiting: [] })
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

  /** Moves the line on to `next`: another toast shown, or none, takes the place of the one there. */
  const move = useCallback((next: Line<Shown>) => {
    const { shown } = line.current
    line.current = next
    if (next.shown === shown) return
    giveBack()
    // The pointer holds it as it held the one it replaces. The keyboard does not: the button it was
    // on went with its toast. Without a toast, what the pointer's events said stays, for the box
    // stays in the page.
    const pointer = pointed()
    holds.current = { pointer: next.shown ? pointer : holds.current.pointer, focus: false }
    setToast(next.shown)
    setClock(next.shown && shownAt(Date.now(), pointer))
  }, [giveBack, pointed])

  const dismiss = useCallback(() => move(gone(line.current)), [move])

  const show = useCallback((content: ToastContent) => {
    const inUse = (movedOn.current === line.current.shown?.id && pointed())
      || (box.current?.contains(document.activeElement) ?? false)
    move(come(line.current, { ...content, id: ++nextId.current }, inUse))
  }, [move, pointed])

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
    // Not while the keyboard is still on the button, as in a window no longer the one in front.
    if (!pointer && !focus && !box.current?.contains(document.activeElement)) move(letGo(line.current))
  }

  const action = toast?.action
  return (
    <ToastContext value={show}>
      {children}
      <div ref={box} className={!toast ? 'toast' : clock?.since === null ? 'toast shown held' : 'toast shown'}
        onPointerEnter={() => hold('pointer', true)} onPointerLeave={() => hold('pointer', false)}
        onPointerMove={(e) => {
          // Not a toast that comes under a pointer at rest, which a browser tells as a move.
          if (e.movementX !== 0 || e.movementY !== 0) movedOn.current = line.current.shown?.id ?? null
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
