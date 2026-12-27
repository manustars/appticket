// The card of a chart: what it shows and how it is told, the legend when there is more than one
// colour to tell apart in it, and a switch between the chart and the table of the same numbers (.chart-card in
// index.css). On paper the table follows the chart. How the chart is drawn is a piece of its own (ColumnChart.tsx, LineChart.tsx,
// BarChart.tsx, WeekGrid.tsx).
import { useState, type ReactNode } from 'react'
import { Card } from './Card'
import { valueWords, type Series, type Slot } from './chart'
import { useI18n } from './i18n/context'
import { useOnPaper } from './paper'
import { SeriesMark } from './SeriesMark'

interface Props {
  title: string
  /** How the numbers are told: by day, by week. */
  line: ReactNode
  /** What a slot is, over their names in the table: "Day". */
  slotHeading: string
  slots: Slot[]
  series: Series[]
  /** What the card says in place of the chart and its table, when there is nothing to show in them. */
  none?: string
  /** The slots and the series drawn; the card makes their table. */
  chart: ReactNode
  /** Under the chart or its table: the button for the slots that are not drawn. */
  more?: ReactNode
}

export function ChartCard({ title, line, slotHeading, slots, series, none, chart, more }: Props) {
  const { t } = useI18n()
  const [asTable, setAsTable] = useState(false)
  const onPaper = useOnPaper()
  const legend = series.some(({ colour }) => colour !== series[0].colour) && <Legend series={series} />
  if (none) return <Card title={title} className="chart-card"><p className="empty">{none}</p></Card>
  if (onPaper) {
    // The table stands after the card, which is never cut, as a long one goes on over the next pages.
    return (
      <div className="chart-and-table">
        <Card title={title} line={line} className="chart-card" actions={legend}>
          {chart}
          {more}
        </Card>
        <ChartTable title={title} slotHeading={slotHeading} slots={slots} series={series} />
      </div>
    )
  }
  return (
    <Card title={title} line={line} className="chart-card" actions={(
      <>
        {!asTable && legend}
        <button type="button" className="quiet" onClick={() => setAsTable(!asTable)}
          aria-label={t(asTable ? 'chart.chartOf' : 'chart.tableOf', { title })}>
          {t(asTable ? 'chart.chart' : 'chart.table')}
        </button>
      </>
    )}>
      {asTable
        ? <ChartTable slotHeading={slotHeading} slots={slots} series={series} />
        : chart}
      {more}
    </Card>
  )
}

function Legend({ series }: { series: Series[] }) {
  return (
    <ul className="legend">
      {series.map((s) => <li key={s.name}><SeriesMark series={s} />{s.name}</li>)}
    </ul>
  )
}

/** The numbers of a chart, a row for each slot. `title`: what they are of, where the card's heading may be on another page. */
function ChartTable({ title, slotHeading, slots, series }: Pick<Props, 'slotHeading' | 'slots' | 'series'> & { title?: string }) {
  const { formatNumber } = useI18n()
  return (
    <div className="table-scroll">
      <table className="chart-table">
        {title && <caption>{title}</caption>}
        <thead>
          <tr>
            <th scope="col">{slotHeading}</th>
            {series.map(({ name }) => <th key={name} scope="col" className="figure">{name}</th>)}
          </tr>
        </thead>
        <tbody>
          {slots.map(({ name, note }, i) => (
            <tr key={name}>
              <th scope="row">{name}{note && <span className="chart-note">{note}</span>}</th>
              {series.map((s) => <td key={s.name} className="figure">{valueWords(s, i, formatNumber)}</td>)}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  )
}
