// A chart of columns: for each slot, one for each series, side by side on one axis of counts
// (.chart in index.css). Drawn as wide as its card, so that its words keep their size in a narrow
// window. A slot shows its values in a tooltip, under the pointer or when the keyboard is on it: the
// chart is one stop for Tab, and the arrow keys, Home and End go along it. A screen reader reads each
// slot with its values, so the tooltip and the axis are not for it.
import { useEffect, useId, useLayoutEffect, useRef, useState, type KeyboardEvent } from 'react'
import { columnHeight, columnPath, columnsIn, countTicks, heightOf, isLabelled, tooltipPlace, type Series, type Slot } from './chart'
import { useI18n } from './i18n/context'
import { Hatching, SeriesMark } from './SeriesMark'
import { seriesFill } from './seriesFill'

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

/**
 * `name`: what the chart shows, for screen readers. A chart of another period is another one, with a
 * `key` of its own, so that the keyboard enters it at its last slot again.
 */
export function ColumnChart({ name, series, slots }: { name: string; series: Series[]; slots: Slot[] }) {
  const { t, formatNumber } = useI18n()
  const [box, width] = useWidth()
  const hatching = useId()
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

  const ticks = countTicks(Math.max(...series.flatMap(({ values }) => values)))
  const top = ticks[ticks.length - 1]
  const plot = HEIGHT - ABOVE - UNDER
  const foot = ABOVE + plot
  // The numbers of the axis stand at its left, the widest of them being the last.
  const left = Math.max(32, 14 + DIGIT * formatNumber(top).length)
  const band = Math.max(0, width - left - 1) / slots.length
  const columns = columnsIn(band, series.length)
  const middle = (i: number) => left + band * (i + 0.5)
  const columnAt = (slot: number, one: number) => left + band * slot + columns.starts[one]
  const values = (i: number) => series.map((s) => `${s.name}: ${formatNumber(s.values[i])}`)

  return (
    <div className="chart" ref={box}>
      {width > 0 && (
        <svg viewBox={`0 0 ${width} ${HEIGHT}`} role="group" aria-label={name} aria-describedby={keys}
          onPointerLeave={() => setPointed(null)}>
          <defs><Hatching id={hatching} /></defs>
          <g aria-hidden="true">
            {ticks.map((tick) => {
              const y = foot - heightOf(tick, top, plot)
              return (
                <g key={tick}>
                  {tick > 0 && <line className="chart-grid" x1={left} x2={width} y1={y} y2={y} />}
                  <text x={left - 8} y={y} dy="0.35em" textAnchor="end">{formatNumber(tick)}</text>
                </g>
              )
            })}
          </g>
          {slots.map((slot, i) => (
            <g key={slot.name} ref={(mark) => { marks.current[i] = mark }} role="img"
              className={shown === i ? 'chart-slot shown' : 'chart-slot'} tabIndex={i === Math.min(entry, last) ? 0 : -1}
              aria-label={[slot.name, ...values(i), slot.note].filter(Boolean).join('. ')}
              onPointerEnter={() => setPointed(i)}
              onFocus={() => { setPointed(null); setFocused(i); setEntry(i) }} onBlur={() => setFocused(null)}
              onKeyDown={(e) => move(e, i)}>
              <rect className="chart-band" x={left + band * i} y={ABOVE} width={band} height={plot} />
              {series.map((s, j) => s.values[i] > 0 && (
                <path key={s.name} {...seriesFill(s.colour, hatching)}
                  d={columnPath(columnAt(i, j), foot, columns.width, columnHeight(s.values[i], top, plot))} />
              ))}
              {isLabelled(i, slots.length, width - left, LABEL_ROOM) && (
                middle(i) + HALF_LABEL > width
                  ? <text x={width} y={HEIGHT - 6} textAnchor="end">{slot.label}</text>
                  : <text x={middle(i)} y={HEIGHT - 6} textAnchor="middle">{slot.label}</text>
              )}
            </g>
          ))}
          <line className="chart-axis" x1={left} x2={width} y1={foot} y2={foot} />
        </svg>
      )}
      <p id={keys} className="visually-hidden">{t('chart.keys')}</p>
      {shown !== null && slots[shown] && (
        <div className="chart-tooltip" aria-hidden="true"
          style={tooltipPlace(columnAt(shown, 0), columnAt(shown, series.length - 1) + columns.width, width)}>
          <p className="chart-tooltip-name">{slots[shown].name}</p>
          {series.map((s) => (
            <p key={s.name}><SeriesMark colour={s.colour} /><strong>{formatNumber(s.values[shown])}</strong> {s.name}</p>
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
