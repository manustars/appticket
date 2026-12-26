// A chart of columns: for each slot, one for each series, side by side on one axis of counts.
import { useId } from 'react'
import { columnHeight, columnPath, columnsIn, countTicks, type Series, type Slot } from './chart'
import { useI18n } from './i18n/context'
import { Hatching } from './SeriesMark'
import { seriesFill } from './seriesFill'
import { SlotChart } from './SlotChart'

/**
 * `name`: what the chart shows, for screen readers. A chart of another period is another one, with a
 * `key` of its own, so that the keyboard enters it at its last slot again. `allLabels` as in SlotChart.
 */
export function ColumnChart({ name, series, slots, allLabels }: {
  name: string
  series: Series<number>[]
  slots: Slot[]
  allLabels?: boolean
}) {
  const { formatNumber } = useI18n()
  const hatching = useId()
  const ticks = countTicks(Math.max(...series.flatMap(({ values }) => values)))
  const top = ticks[ticks.length - 1]
  return (
    <SlotChart name={name} series={series} slots={slots} ticks={ticks} tickWords={formatNumber} allLabels={allLabels}
      extent={(band) => {
        const { starts, width } = columnsIn(band, series.length)
        return { start: starts[0], end: starts[starts.length - 1] + width }
      }}
      over={() => <defs><Hatching id={hatching} /></defs>}
      inSlot={(i, { band, start, foot, plot }) => {
        const { starts, width } = columnsIn(band, series.length)
        return series.map((s, j) => s.values[i] > 0 && (
          <path key={s.name} {...seriesFill(s.colour, hatching)}
            d={columnPath(start(i) + starts[j], foot, width, columnHeight(s.values[i], top, plot))} />
        ))
      }} />
  )
}
