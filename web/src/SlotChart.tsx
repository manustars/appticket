// A chart that goes along slots, as days or weeks, on one axis: what is the same however its values
// are drawn, in columns (ColumnChart.tsx) or in lines (LineChart.tsx); .chart in index.css. Drawn as
// wide as its card, so that its words keep their size in a narrow window. A slot shows its values in
// a tooltip, under the pointer or when the keyboard is on it: the chart is one stop for Tab, and the
// arrow keys, Home and End go along it. A screen reader reads each slot with its values, so the
// tooltip and the axis are not for it.
import { useEffect, useId, useLayoutEffect, useRef, useState, type KeyboardEvent, type ReactNode } from 'react'
import { heightOf, isLabelled, tooltipPlace, valueWords, type Series, type Slot } from './chart'
import { useI18n } from './i18n/context'
import { SeriesMark } from './SeriesMark'

const HEIGHT = 236
/** Room above the highest line for half its number, and under the axis for the labels. */
const ABOVE = 10
const UNDER = 26
/** The room a slot's label takes under the axis, with some to keep it apart from the next. */
const LABEL_ROOM = 92
/** Half of the longest label: closer than this to the end of the chart, a label ends there. */
const HALF_LABEL = 32
/** The width of a digit on the axis, at the size of its words. */
const DIGIT = 7.5

/** Where things stand in the chart, in pixels. */
export interface Places {
  /** Where the slots start, and where they end. */
  left: number
  right: number
  /** Where the axis is, and how high the highest of its marks stands above it. */
  foot: number
  plot: number
  /** How wide a slot is. */
  band: number
  /** Where the slot at an index starts. */
  start: (index: number) => number
  /** Where a value stands. */
  y: (value: number) => number
}

interface Props {
  /** What the chart shows, for screen readers. */
  name: string
  slots: Slot[]
  series: Series[]
  /** The values the axis is marked at, from its foot to its top. */
  ticks: number[]
  tickWords: (value: number) => string
  /** What each slot has drawn in it. */
  inSlot?: (index: number, places: Places) => ReactNode
  /** What is drawn over all of them, that neither the pointer nor a screen reader meets. */
  over?: (places: Places) => ReactNode
  /** From where to where the marks of a slot go in it, which the tooltip stands beside. */
  marks: (band: number) => { start: number; end: number }
}

export function SlotChart({ name, slots, series, ticks, tickWords, inSlot, over, marks: marksIn }: Props) {
  const { t, formatNumber } = useI18n()
  const [box, width] = useWidth()
  const keys = useId()
  const marks = useRef<(SVGGElement | null)[]>([])
  const [pointed, setPointed] = useState<number | null>(null)
  const [focused, setFocused] = useState<number | null>(null)
  // Where Tab enters the chart: where the keyboard was, at first on the last slot.
  const [entry, setEntry] = useState(slots.length - 1)
  const last = slots.length - 1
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
    const to = { ArrowLeft: from - 1, ArrowRight: from + 1, Home: 0, End: last }[e.key]
    if (to === undefined) return
    e.preventDefault()
    marks.current[Math.min(last, Math.max(0, to))]?.focus()
  }

  const [bottom, top] = [ticks[0], ticks[ticks.length - 1]]
  const plot = HEIGHT - ABOVE - UNDER
  const foot = ABOVE + plot
  // The numbers of the axis stand at its left.
  const left = Math.max(32, 14 + DIGIT * Math.max(...ticks.map((tick) => tickWords(tick).length)))
  const band = Math.max(0, width - left - 1) / slots.length
  const start = (i: number) => left + band * i
  const middle = (i: number) => left + band * (i + 0.5)
  const y = (value: number) => foot - heightOf(value - bottom, top - bottom, plot)
  const places = { left, right: width, foot, plot, band, start, y }
  const marked = marksIn(band)
  const values = (i: number) => series.map((s) => `${s.name}: ${valueWords(s, i, formatNumber)}`)

  return (
    <div className="chart" ref={box}>
      {width > 0 && (
        <svg viewBox={`0 0 ${width} ${HEIGHT}`} role="group" aria-label={name} aria-describedby={keys}
          onPointerLeave={() => setPointed(null)}>
          <g aria-hidden="true">
            {ticks.map((tick) => (
              <g key={tick}>
                {tick > bottom && <line className="chart-grid" x1={left} x2={width} y1={y(tick)} y2={y(tick)} />}
                <text x={left - 8} y={y(tick)} dy="0.35em" textAnchor="end">{tickWords(tick)}</text>
              </g>
            ))}
          </g>
          {slots.map((slot, i) => (
            <g key={slot.name} ref={(mark) => { marks.current[i] = mark }} role="img"
              className={shown === i ? 'chart-slot shown' : 'chart-slot'} tabIndex={i === Math.min(entry, last) ? 0 : -1}
              aria-label={[slot.name, ...values(i), slot.note].filter(Boolean).join('. ')}
              onPointerEnter={() => setPointed(i)}
              onFocus={() => { setPointed(null); setFocused(i); setEntry(i) }} onBlur={() => setFocused(null)}
              onKeyDown={(e) => move(e, i)}>
              <rect className="chart-band" x={start(i)} y={ABOVE} width={band} height={plot} />
              {inSlot?.(i, places)}
              {isLabelled(i, slots.length, width - left, LABEL_ROOM) && (
                middle(i) + HALF_LABEL > width
                  ? <text x={width} y={HEIGHT - 6} textAnchor="end">{slot.label}</text>
                  : <text x={middle(i)} y={HEIGHT - 6} textAnchor="middle">{slot.label}</text>
              )}
            </g>
          ))}
          <line className="chart-axis" x1={left} x2={width} y1={foot} y2={foot} />
          {over && <g className="chart-over" aria-hidden="true">{over(places)}</g>}
        </svg>
      )}
      <p id={keys} className="visually-hidden">{t('chart.keys')}</p>
      {shown !== null && slots[shown] && (
        <div className="chart-tooltip" aria-hidden="true"
          style={tooltipPlace(start(shown) + marked.start, start(shown) + marked.end, width)}>
          <p className="chart-tooltip-name">{slots[shown].name}</p>
          {series.map((s) => (
            <p key={s.name}><SeriesMark series={s} /><strong>{valueWords(s, shown, formatNumber)}</strong> {s.name}</p>
          ))}
          {slots[shown].note && <p className="chart-note">{slots[shown].note}</p>}
        </div>
      )}
    </div>
  )
}

/** An element's width, 0 until it is in the page. */
function useWidth() {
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
