// The Overview of the statistics: how many tickets come in and how many are solved, over the period
// and through it.
import type { StatisticsFigure, StatisticsOverview } from './api/client'
import type { Series } from './chart'
import { ChartCard } from './ChartCard'
import { ColumnChart } from './ColumnChart'
import { CountBox } from './CountBox'
import { useI18n } from './i18n/context'
import { bucketSlot, changeWords, noneOverTime, overTimeWords } from './statisticsWords'

export function StatisticsOverviewTab({ answer }: { answer: StatisticsOverview }) {
  const i18n = useI18n()
  const { t } = i18n
  const { bucket_size: size, buckets } = answer.over_time
  const title = t('statistics.overTime')
  const slots = buckets.map((bucket) => bucketSlot(bucket, size, answer.complete_from, i18n))
  const series: Series[] = [
    { name: t('statistics.overTime.opened'), colour: 1, values: buckets.map(({ opened }) => opened) },
    { name: t('statistics.overTime.resolved'), colour: 2, values: buckets.map(({ resolved }) => resolved) },
  ]
  return (
    <>
      <div className="count-boxes">
        <Figure label={t('statistics.opened')} figure={answer.opened} />
        <Figure label={t('statistics.resolved')} figure={answer.resolved} />
      </div>
      <ChartCard title={title} line={overTimeWords(answer.over_time, i18n)} none={noneOverTime(answer, i18n)}
        slotHeading={t(`statistics.bucket.${size}`)} slots={slots} series={series}
        chart={<ColumnChart key={`${answer.period.from} ${answer.period.to}`} name={title} series={series} slots={slots} />} />
    </>
  )
}

/** A figure in its box, with its change against the period before under it. */
function Figure({ label, figure }: { label: string; figure: StatisticsFigure }) {
  const i18n = useI18n()
  const { arrow, words } = changeWords(figure, i18n)
  return (
    <CountBox label={label} value={i18n.formatNumber(figure.value)} empty={figure.value === 0}
      // The words say what the arrow does.
      line={<>{arrow && <span aria-hidden="true">{arrow} </span>}{words}</>} />
  )
}
