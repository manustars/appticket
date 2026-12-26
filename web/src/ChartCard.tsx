// The card of a chart: what it shows and how it is told, the legend when there is more than one
// thing in it, and a switch between the chart and the table of the same numbers (.chart-card in
// index.css). How the chart is drawn is a piece of its own (ColumnChart.tsx).
import { useState, type ReactNode } from 'react'
import { Card } from './Card'
import type { Series, Slot } from './chart'
import { useI18n } from './i18n/context'
import { SeriesMark } from './SeriesMark'

interface Props {
  title: string
  /** How the numbers are told: by day, by week. */
  line: ReactNode
  /** What a slot is, over their names in the table: "Day". */
  slotHeading: string
  slots: Slot[]
  series: Series[]
  /** What the card says in place of a chart that would be empty, when no slot counts anything. */
  none: string
  /** Draws the chart; the card draws its table. */
  chart: (series: Series[], slots: Slot[]) => ReactNode
}

export function ChartCard({ title, line, slotHeading, slots, series, none, chart }: Props) {
  const { t } = useI18n()
  const [asTable, setAsTable] = useState(false)
  if (series.every(({ values }) => values.every((value) => value === 0))) {
    return <Card title={title} className="chart-card"><p className="empty">{none}</p></Card>
  }
  return (
    <Card title={title} line={line} className="chart-card" actions={(
      <>
        {!asTable && series.length > 1 && <Legend series={series} />}
        <button type="button" className="quiet" onClick={() => setAsTable(!asTable)}
          aria-label={t(asTable ? 'chart.chartOf' : 'chart.tableOf', { title })}>
          {t(asTable ? 'chart.chart' : 'chart.table')}
        </button>
      </>
    )}>
      {asTable
        ? <ChartTable slotHeading={slotHeading} slots={slots} series={series} />
        : chart(series, slots)}
    </Card>
  )
}

function Legend({ series }: { series: Series[] }) {
  return (
    <ul className="legend">
      {series.map(({ name, colour }) => <li key={name}><SeriesMark colour={colour} />{name}</li>)}
    </ul>
  )
}

/** The numbers of a chart, a row for each slot. */
function ChartTable({ slotHeading, slots, series }: Pick<Props, 'slotHeading' | 'slots' | 'series'>) {
  const { formatNumber } = useI18n()
  return (
    <div className="table-scroll">
      <table className="chart-table">
        <thead>
          <tr>
            <th scope="col">{slotHeading}</th>
            {series.map(({ name }) => <th key={name} scope="col">{name}</th>)}
          </tr>
        </thead>
        <tbody>
          {slots.map(({ name, note }, i) => (
            <tr key={name}>
              <th scope="row">{name}{note && <span className="chart-note">{note}</span>}</th>
              {series.map((s) => <td key={s.name}>{formatNumber(s.values[i])}</td>)}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  )
}
