// The Overview of the statistics: how many tickets come in and how many are solved, over the period
// and through it.
import type { StatisticsOverview } from './api/client'
import type { Series } from './chart'
import { ChartCard } from './ChartCard'
import { ColumnChart } from './ColumnChart'
import { FigureBox } from './FigureBox'
import { useI18n } from './i18n/context'
import { bucketSlot, noneOverTime, overTimeWords } from './statisticsWords'

export function StatisticsOverviewTab({ answer }: { answer: StatisticsOverview }) {
  const i18n = useI18n()
  const { t } = i18n
  const { bucket_size: size, buckets } = answer.over_time
  const title = t('statistics.overTime')
  const slots = buckets.map((bucket) => bucketSlot(bucket, size, answer.complete_from, i18n))
  const series: Series<number>[] = [
    { name: t('statistics.overTime.opened'), colour: 1, values: buckets.map(({ opened }) => opened) },
    { name: t('statistics.overTime.resolved'), colour: 2, values: buckets.map(({ resolved }) => resolved) },
  ]
  return (
    <>
      <div className="count-boxes">
        <FigureBox label={t('statistics.opened')} figure={answer.opened} />
        <FigureBox label={t('statistics.resolved')} figure={answer.resolved} />
      </div>
      <ChartCard title={title} line={overTimeWords(answer.over_time, i18n)} none={noneOverTime(answer, i18n)}
        slotHeading={t(`statistics.bucket.${size}`)} slots={slots} series={series}
        chart={<ColumnChart key={`${answer.period.from} ${answer.period.to}`} name={title} series={series} slots={slots} />} />
    </>
  )
}
