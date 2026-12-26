// A breakdown as horizontal bars, one for each slot of a chart's only series, the longest as wide as
// there is room (.bar-chart in index.css). Each has its name before it and its value after it, which
// the pointer or the keyboard have nothing to add to.
import type { Series, Slot } from './chart'
import { useI18n } from './i18n/context'
import { MeasureBar } from './MeasureBar'

export function BarChart({ name, slots, series }: { name: string; slots: Slot[]; series: Series<number> }) {
  const { formatNumber } = useI18n()
  const most = Math.max(...series.values)
  return (
    <ul className="bar-chart" aria-label={name}>
      {slots.map((slot, i) => (
        <li key={slot.name}>
          <span>{slot.name}</span>
          <span className="bar-chart-value">
            <MeasureBar fill={most > 0 ? series.values[i] / most : 0} />
            <strong>{formatNumber(series.values[i])}</strong>
          </span>
        </li>
      ))}
    </ul>
  )
}
