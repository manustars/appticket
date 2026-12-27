// A chart that goes along slots, as days or weeks, on one axis: what is the same however its values
// are drawn, in columns (ColumnChart.tsx) or in lines (LineChart.tsx); .chart in index.css. Drawn as
// wide as its card, so that its words keep their size in a narrow window. A slot shows its values in
// a tooltip, under the pointer or when the keyboard is on it: the chart is one stop for Tab, and the
// arrow keys, Home and End go along it. A screen reader reads each slot with its values, so the
// tooltip and the axis are not for it.
import { useId, type ReactNode } from 'react'
import { heightOf, isLabelled, tooltipPlace, valueWords, type Series, type Slot } from './chart'
import { ChartTooltip } from './ChartTooltip'
import { useI18n } from './i18n/context'
import { useChartSlots, useWidth } from './useChartSlots'

const HEIGHT = 236
/** Room above the highest line for half its number, and under the axis for the labels. */
const ABOVE = 10
const UNDER = 26
/** The room a slot's label takes under the axis, with some to keep it apart from the next. */
const LABEL_ROOM = 92
/** Half of the longest label: closer than this to the end of the chart, a label ends there. */
const HALF_LABEL = 32
/** The room the longest label with a second form takes: in a narrower slot it is on two lines. */
const SHORT_LABEL_ROOM = 70
const LINE = 14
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
  /** From where to where what is drawn of a slot goes in it, which the tooltip stands beside. */
  extent: (band: number) => { start: number; end: number }
  /** For a few slots of short labels: each has its own, however narrow the chart is. */
  allLabels?: boolean
}

export function SlotChart({ name, slots, series, ticks, tickWords, inSlot, over, extent, allLabels = false }: Props) {
  const { t, formatNumber } = useI18n()
  const [box, width] = useWidth()
  const keys = useId()
  const { shown, leave, slot: slotProps } =
    useChartSlots(slots.length, { back: 'ArrowLeft', on: 'ArrowRight', first: slots.length - 1 })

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
  const drawn = extent(band)
  // With less room, a label that has two lines is on them.
  const stacked = allLabels && band < SHORT_LABEL_ROOM && slots.some((slot) => slot.stacked)
  const height = HEIGHT + (stacked ? LINE : 0)
  const label = (i: number, slot: Slot) => {
    if (stacked && slot.stacked) {
      return (
        <text x={middle(i)} y={HEIGHT - 6} textAnchor="middle">
          {slot.stacked[0]}<tspan x={middle(i)} dy={LINE}>{slot.stacked[1]}</tspan>
        </text>
      )
    }
    return middle(i) + HALF_LABEL > width
      ? <text x={width} y={HEIGHT - 6} textAnchor="end">{slot.label}</text>
      : <text x={middle(i)} y={HEIGHT - 6} textAnchor="middle">{slot.label}</text>
  }
  const values = (i: number) => series.map((s) => `${s.name}: ${valueWords(s, i, formatNumber)}`)

  return (
    <div className="chart" ref={box}>
      {width > 0 && (
        <svg viewBox={`0 0 ${width} ${height}`} role="group" aria-label={name} aria-describedby={keys}
          onPointerLeave={leave}>
          <g aria-hidden="true">
            {ticks.map((tick) => (
              <g key={tick}>
                {tick > bottom && <line className="chart-grid" x1={left} x2={width} y1={y(tick)} y2={y(tick)} />}
                <text x={left - 8} y={y(tick)} dy="0.35em" textAnchor="end">{tickWords(tick)}</text>
              </g>
            ))}
          </g>
          {slots.map((slot, i) => (
            <g key={slot.name} {...slotProps(i)}
              aria-label={[slot.name, ...values(i), slot.note].filter(Boolean).join('. ')}>
              <rect className="chart-band" x={start(i)} y={ABOVE} width={band} height={plot} />
              {inSlot?.(i, places)}
              {(allLabels || isLabelled(i, slots.length, width - left, LABEL_ROOM)) && label(i, slot)}
            </g>
          ))}
          <line className="chart-axis" x1={left} x2={width} y1={foot} y2={foot} />
          {over && <g className="chart-over" aria-hidden="true">{over(places)}</g>}
        </svg>
      )}
      <p id={keys} className="visually-hidden">{t('chart.keys')}</p>
      {shown !== null && slots[shown] && (
        <ChartTooltip slot={slots[shown]} series={series} index={shown}
          place={tooltipPlace(start(shown) + drawn.start, start(shown) + drawn.end, width)} />
      )}
    </div>
  )
}
