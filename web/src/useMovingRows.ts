import { useEffect, useLayoutEffect, useRef, useState, type FocusEvent, type RefObject } from 'react'
import { flushSync } from 'react-dom'
import { changedGroup, type Group } from './queue'

/**
 * Whether a row is seen to move: not where the browser cannot show it, nor to whoever asked for
 * less motion, nor over an open dialog, which the browser would draw the row upon.
 */
const seenToMove = () => 'startViewTransition' in document && !document.hidden
  && !window.matchMedia('(prefers-reduced-motion: reduce)').matches && document.querySelector('dialog[open]') === null

/**
 * The groups to draw in `queue`, whose rows carry their ticket's number in data-ticket. A row that
 * changes group is seen to go from the one to the other, by a view transition of that row alone: the
 * page around it stays live meanwhile (::view-transition in index.css). Until the browser starts it,
 * which is the next frame, the groups are those drawn before. The focus stays on a row that moves:
 * it is drawn anew in its new group. `onFocus` and `onBlur` go on the queue.
 */
export function useMovingRows(groups: Group[], queue: RefObject<HTMLElement | null>) {
  const [drawn, setDrawn] = useState(groups)
  const latest = useRef(groups)
  useLayoutEffect(() => {
    latest.current = groups
  })
  const moving = drawn !== groups && changedGroup(drawn, groups).length > 0 && seenToMove()
  if (drawn !== groups && !moving) setDrawn(groups)

  // Asked of the browser and not begun yet: it then draws the latest groups.
  const asked = useRef(false)
  useEffect(() => {
    if (!moving || asked.current) return
    asked.current = true
    const numbers = changedGroup(drawn, groups)
    const rows = () => numbers.flatMap((number) => {
      const row = queue.current?.querySelector<HTMLElement>(`[data-ticket="${number}"]`)
      return row ? [{ row, name: `row-${number}` }] : []
    })
    const named = () => rows().forEach(({ row, name }) => { row.style.viewTransitionName = name })
    named()
    const transition = document.startViewTransition(() => {
      asked.current = false
      flushSync(() => setDrawn(latest.current))
      named()
    })
    // Refused when the window is hidden meanwhile, or another begins: the rows are in place anyway.
    transition.ready.catch(() => {})
    void transition.finished.finally(() => rows().forEach(({ row }) => { row.style.viewTransitionName = '' }))
  }, [moving, drawn, groups, queue])

  // The ticket whose row has the focus. A row taken off the page tells nobody that it lost it.
  const focused = useRef<string | null>(null)
  useLayoutEffect(() => {
    if (focused.current === null || document.activeElement !== document.body) return
    const row = queue.current?.querySelector<HTMLElement>(`[data-ticket="${focused.current}"]`)
    // One that left the queue is not waited for.
    if (row) row.focus({ preventScroll: true })
    else focused.current = null
  })
  return {
    drawn: moving ? drawn : groups,
    onFocus: (e: FocusEvent) => { focused.current = e.target.getAttribute('data-ticket') },
    onBlur: () => { focused.current = null },
  }
}
