// A breakdown as horizontal bars, one for each slot of a chart's only series: its name before the bar,
// cut where it takes more than half the chart, and its value after it (.chart in index.css). A slot has its tooltip as in the charts along time,
// and the up and down arrows go from one to the next.
import { useId } from 'react'
import { barPath, barsIn, columnHeight, cutName, valueWords, type Series, type Slot } from './chart'
import { ChartTooltip } from './ChartTooltip'
import { useI18n } from './i18n/context'
import { useChartSlots, useWidth } from './useChartSlots'

const ROW = 32
const BAR = 14

/** `name`: what the chart shows, for screen readers. */
export function BarChart({ name, slots, series }: { name: string; slots: Slot[]; series: Series<number> }) {
  const { t, formatNumber } = useI18n()
  const [box, width] = useWidth()
  const keys = useId()
  const { shown, leave, slot: slotProps } = useChartSlots(slots.length, { back: 'ArrowUp', on: 'ArrowDown', first: 0 })
  const words = series.values.map((_, i) => valueWords(series, i, formatNumber))
  const { left, room, letters } = barsIn(width, slots.map(({ label }) => label), words)
  // Where nothing is counted there is no bar at all.
  const most = Math.max(1, ...series.values)
  const long = (i: number) => columnHeight(series.values[i], most, room)
  return (
    <div className="chart" ref={box}>
      {width > 0 && (
        <svg viewBox={`0 0 ${width} ${ROW * slots.length}`} role="group" aria-label={name} aria-describedby={keys}
          onPointerLeave={leave}>
          {slots.map((slot, i) => {
            const middle = ROW * (i + 0.5)
            return (
              <g key={slot.name} {...slotProps(i)}
                aria-label={[slot.name, `${series.name}: ${words[i]}`, slot.note].filter(Boolean).join('. ')}>
                <rect className="chart-band" x="1" y={ROW * i + 1} width={width - 2} height={ROW - 2} />
                <text className="chart-name" x="6" y={middle} dy="0.35em">{cutName(slot.label, letters)}</text>
                {series.values[i] > 0 && (
                  <path className={`series-${series.colour}`} d={barPath(left, middle - BAR / 2, long(i), BAR)} />
                )}
                <text className="chart-value" x={left + long(i) + 8} y={middle} dy="0.35em">{words[i]}</text>
              </g>
            )
          })}
        </svg>
      )}
      <p id={keys} className="visually-hidden">{t('chart.keysUpAndDown')}</p>
      {shown !== null && slots[shown] && (
        <ChartTooltip slot={slots[shown]} series={[series]} index={shown}
          // Under its bar in the upper half and over it in the lower one, so that it stays by the chart.
          place={{
            left, maxWidth: width - left,
            ...(shown < slots.length / 2 ? { top: ROW * (shown + 1) } : { top: 'auto', bottom: ROW * (slots.length - shown) }),
          }} />
      )}
    </div>
  )
}
