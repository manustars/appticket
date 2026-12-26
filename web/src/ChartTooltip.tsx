// The tooltip of a chart's slot: its name, its values and its note. A screen reader has them on the
// slot itself.
import type { CSSProperties } from 'react'
import { valueWords, type Series, type Slot } from './chart'
import { useI18n } from './i18n/context'
import { SeriesMark } from './SeriesMark'

/** `place`: where it stands in the chart. */
export function ChartTooltip({ slot, series, index, place }: {
  slot: Slot
  series: Series[]
  index: number
  place: CSSProperties
}) {
  const { formatNumber } = useI18n()
  return (
    <div className="chart-tooltip" aria-hidden="true" style={place}>
      <p className="chart-tooltip-name">{slot.name}</p>
      {series.map((s) => (
        <p key={s.name}><SeriesMark series={s} /><strong>{valueWords(s, index, formatNumber)}</strong> {s.name}</p>
      ))}
      {slot.note && <p className="chart-note">{slot.note}</p>}
    </div>
  )
}
