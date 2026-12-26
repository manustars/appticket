// What the slots of a chart do under the pointer and the keyboard, however the chart is drawn
// (SlotChart.tsx, BarChart.tsx): the one shown has the tooltip, the chart is one stop for Tab, and
// two arrow keys, Home and End go along it. And how wide the chart is, as its words keep their size.
import { useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent } from 'react'

/** `back` and `on` are the keys to the slot before and to the next; Tab enters first at `first`. */
export function useChartSlots(count: number, { back, on, first }: { back: string; on: string; first: number }) {
  const marks = useRef<(SVGGElement | null)[]>([])
  const [pointed, setPointed] = useState<number | null>(null)
  const [focused, setFocused] = useState<number | null>(null)
  // Where Tab enters the chart: where the keyboard was.
  const [entry, setEntry] = useState(first)
  const last = count - 1
  // The slot the pointer or the keyboard came to last: focus clears where the pointer was left.
  const shown = pointed ?? focused
  const isShown = shown !== null
  // Escape puts the tooltip away, wherever the keyboard is.
  useEffect(() => {
    if (!isShown) return
    const away = (e: globalThis.KeyboardEvent) => {
      if (e.key !== 'Escape') return
      setPointed(null)
      setFocused(null)
    }
    document.addEventListener('keydown', away)
    return () => document.removeEventListener('keydown', away)
  }, [isShown])

  const move = (e: KeyboardEvent, from: number) => {
    if (e.ctrlKey || e.metaKey || e.altKey) return
    const to = { [back]: from - 1, [on]: from + 1, Home: 0, End: last }[e.key]
    if (to === undefined) return
    e.preventDefault()
    marks.current[Math.min(last, Math.max(0, to))]?.focus()
  }
  return {
    shown,
    /** For when the pointer leaves the chart. */
    leave: () => setPointed(null),
    /** What the drawing of the slot at an index is given. */
    slot: (i: number) => ({
      ref: (mark: SVGGElement | null) => { marks.current[i] = mark },
      role: 'img',
      className: shown === i ? 'chart-slot shown' : 'chart-slot',
      tabIndex: i === Math.min(entry, last) ? 0 : -1,
      onPointerEnter: () => setPointed(i),
      onFocus: () => { setPointed(null); setFocused(i); setEntry(i) },
      onBlur: () => setFocused(null),
      onKeyDown: (e: KeyboardEvent) => move(e, i),
    }),
  }
}

/** An element's width, 0 until it is in the page. */
export function useWidth() {
  const box = useRef<HTMLDivElement>(null)
  const [width, setWidth] = useState(0)
  useLayoutEffect(() => {
    const element = box.current
    if (!element) return
    const measure = () => setWidth(element.clientWidth)
    measure()
    const sizes = new ResizeObserver(measure)
    sizes.observe(element)
    return () => sizes.disconnect()
  }, [])
  return [box, width] as const
}
