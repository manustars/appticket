// A week as a grid: a row for each day and a cell for each of its hours, the darker the more it counts
// (--heat-1 to --heat-4 in index.css), with the scale of the shades under it. A cell has its tooltip as
// the slots of the other charts have; the left and right arrows go along a day, up and down from day
// to day. Drawn as wide as its card, with as many of the hours written over it as fit.
import { useId } from 'react'
import { hoursEvery, SHADES, shadeOf, type Series } from './chart'
import { ChartTooltip } from './ChartTooltip'
import { useI18n } from './i18n/context'
import { useChartSlots, useWidth } from './useChartSlots'

const ROW = 26
/** Room over the rows for the hours, and before them for the names of the days. */
const HEAD = 20
const LEFT = 40
/** Half the gap between two cells. */
const GAP = 1
/** How far the tooltip is from its cell. */
const BESIDE = 4

/** A day of the week: its name, in short too, and what each of its hours counts. */
export interface DayOfWeek {
  name: string
  short: string
  byHour: number[]
}

/** `name`: what the grid shows, for screen readers. `counted`: what a cell counts. */
export function WeekGrid({ name, days, hours, counted }: { name: string; days: DayOfWeek[]; hours: string[]; counted: string }) {
  const { t, formatNumber } = useI18n()
  const [box, width] = useWidth()
  const keys = useId()
  const across = hours.length
  const values = days.flatMap(({ byHour }) => byHour)
  const { shown, leave, slot: slotProps } =
    useChartSlots(values.length, { back: 'ArrowLeft', on: 'ArrowRight', first: 0, across })
  const most = Math.max(...values)
  const cell = Math.max(0, width - LEFT) / across
  const every = hoursEvery(cell)
  const height = HEAD + ROW * days.length
  const placeOf = (i: number) => ({ day: Math.floor(i / across), hour: i % across })
  const nameOf = (i: number) => `${days[placeOf(i).day].name}, ${hours[placeOf(i).hour]}`
  const series: Series = { name: counted, colour: 1, values }

  /** Under the cell in the upper days and over it in the others, towards the middle of the grid. */
  const tooltipOf = (i: number) => {
    const { day, hour } = placeOf(i)
    const x = LEFT + cell * hour
    return {
      ...(day < days.length / 2 ? { top: HEAD + ROW * (day + 1) + BESIDE } : { top: 'auto', bottom: height - HEAD - ROW * day + BESIDE }),
      ...(hour < across / 2 ? { left: x, maxWidth: width - x } : { right: width - x - cell, maxWidth: x + cell }),
    }
  }

  return (
    <>
      <div className="chart" ref={box}>
        {width > 0 && (
          <svg viewBox={`0 0 ${width} ${height}`} role="group" aria-label={name} aria-describedby={keys} onPointerLeave={leave}>
            <g aria-hidden="true">
              {hours.map((hour, h) => h % every === 0 && (
                <text key={hour} x={LEFT + cell * (h + 0.5)} y={HEAD - 7} textAnchor="middle">{h}</text>
              ))}
              {days.map((day, d) => <text key={day.name} x="0" y={HEAD + ROW * (d + 0.5)} dy="0.35em">{day.short}</text>)}
            </g>
            {values.map((value, i) => {
              const { day, hour } = placeOf(i)
              const place = {
                x: LEFT + cell * hour + GAP, y: HEAD + ROW * day + GAP,
                width: Math.max(0, cell - 2 * GAP), height: ROW - 2 * GAP, rx: 2,
              }
              return (
                <g key={nameOf(i)} {...slotProps(i)} aria-label={`${nameOf(i)}. ${counted}: ${formatNumber(value)}`}>
                  <rect className={`heat heat-${shadeOf(value, most)}`} {...place} />
                  <rect className="heat-ring" {...place} />
                </g>
              )
            })}
          </svg>
        )}
        <p id={keys} className="visually-hidden">{t('chart.keysOfGrid')}</p>
        {shown !== null && <ChartTooltip slot={{ label: '', name: nameOf(shown) }} series={[series]} index={shown} place={tooltipOf(shown)} />}
      </div>
      <p className="heat-scale">
        {t('chart.scaleNone')}
        <svg width={(SHADES + 1) * 18} height="12" aria-hidden="true">
          {Array.from({ length: SHADES + 1 }, (_, shade) => (
            <rect key={shade} className={`heat heat-${shade}`} x={18 * shade + 1} y="1" width="16" height="10" rx="2" />
          ))}
        </svg>
        {t('chart.scaleMost', { count: most })}
      </p>
    </>
  )
}
