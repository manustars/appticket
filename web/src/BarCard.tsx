// A count told by one thing it is made of, as horizontal bars in a card with their table.
import type { ReactNode } from 'react'
import { BarChart } from './BarChart'
import type { Series } from './chart'
import { ChartCard } from './ChartCard'
import { useI18n } from './i18n/context'
import { useOnPaper } from './paper'

/** The bars that fit on a page of paper under the heading of their card, also with each name over its bar. */
const barsOnPage = 10

/**
 * `counted`: what the bars count. `none`: what is said in their place when there is nothing to count.
 * A row's `words` say its value where the number alone does not. `more`: the button for the rows left out.
 * On paper every row is in the table, and the chart draws the first ones when all would not fit on a page.
 */
export function BarCard({ title, line, none, slotHeading, counted, rows, more }: {
  title: string
  line: string
  none: string | undefined
  slotHeading: string
  counted: string
  rows: { name: string; value: number; words?: string }[]
  more?: ReactNode
}) {
  const { t, formatNumber } = useI18n()
  const slots = rows.map(({ name }) => ({ label: name, name }))
  const series: Series<number> = {
    name: counted, colour: 1, values: rows.map(({ value }) => value),
    words: rows.map(({ value, words }) => words ?? formatNumber(value)),
  }
  const cut = useOnPaper() && rows.length > barsOnPage
  const drawn = cut ? barsOnPage : rows.length
  return (
    <ChartCard title={title} line={line} none={none} slotHeading={slotHeading} slots={slots} series={[series]}
      more={cut ? <p className="hint">{t('statistics.paper.barsCut', { drawn: formatNumber(drawn), of: formatNumber(rows.length) })}</p> : more}
      chart={<BarChart name={title} slots={slots.slice(0, drawn)} series={{ ...series, values: series.values.slice(0, drawn) }} />} />
  )
}
