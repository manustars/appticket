// The Overview of the statistics: how many tickets come in and how many are solved, over the period
// and through it, and how long that takes; how many are left open, how old those open now are and how many are at risk; and
// when the tickets arrive, where from and with which priority.
import type { StatisticsOverview } from './api/client'
import { BarCard } from './BarCard'
import type { LineSeries, Series } from './chart'
import { ChartCard } from './ChartCard'
import { ColumnChart } from './ColumnChart'
import { CountBox } from './CountBox'
import { useTold } from './customerReport'
import { FigureBox } from './FigureBox'
import { useI18n } from './i18n/context'
import { LineChart } from './LineChart'
import { OpenNowBox } from './OpenNowBox'
import { TimeBox, TimesLeftOut } from './TimeBox'
import { TimesNotTold, type WithTimes } from './TimesNotTold'
import { dayName, week } from './slaWords'
import {
  ageSlot, bucketSlot, hourWords, noneOpened, noneOverTime, noneStillOpen, overTimeWords, periodKey, stillOpenSlot,
} from './statisticsWords'
import { WeekGrid } from './WeekGrid'

const tellsTimes = (answer: StatisticsOverview): answer is WithTimes<StatisticsOverview, 'hours' | 'first_response' | 'solution'> =>
  answer.times_told

export function StatisticsOverviewTab({ answer }: { answer: StatisticsOverview }) {
  const i18n = useI18n()
  const { t } = i18n
  const told = useTold('overview')
  const atRisk = answer.times_told && told('at_risk_now')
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
        {tellsTimes(answer) && (
          <>
            <TimeBox of="firstResponse" told="median" figure={answer.first_response} hours={answer.hours} />
            <TimeBox of="solution" told="median" figure={answer.solution} hours={answer.hours} />
          </>
        )}
        <OpenNowBox openNow={answer.open_now} />
        {atRisk && <AtRiskNowBox atRisk={answer.at_risk_now} />}
      </div>
      {tellsTimes(answer) && <TimesLeftOut first={answer.first_response} solution={answer.solution} />}
      <p className="muted">{t(atRisk ? 'statistics.nowLine' : 'statistics.report.nowLine')}</p>
      {!answer.times_told && <TimesNotTold />}
      <ChartCard title={title} line={overTimeWords(answer.over_time, i18n)} none={noneOverTime(answer, i18n)}
        slotHeading={t(`statistics.bucket.${size}`)} slots={slots} series={series}
        chart={<ColumnChart key={periodKey(answer.period)} name={title} series={series} slots={slots} />} />
      <div className="share-cards">
        <StillOpen answer={answer} />
        <Ages answer={answer} />
      </div>
      <Arrivals answer={answer} />
      <div className="share-cards">
        <Breakdown answer={answer} title={t('statistics.byOrigin')} slotHeading={t('statistics.origin')}
          rows={answer.by_origin.map(({ origin, tickets }) => ({ name: t(`statistics.origin.${origin}`), value: tickets }))} />
        <Breakdown answer={answer} title={t('statistics.byPriority')} line={t('statistics.byPriorityLine')}
          slotHeading={t('ticket.priority')}
          rows={answer.by_priority.map(({ priority, tickets }) => ({ name: t(`priority.${priority}`), value: tickets }))} />
      </div>
    </>
  )
}

/** The tickets open now with a deadline at risk or missed: none to tell while there is no SLA. */
function AtRiskNowBox({ atRisk }: { atRisk: StatisticsOverview['at_risk_now'] }) {
  const { t, formatNumber } = useI18n()
  const noSla = atRisk === null || atRisk === undefined
  return (
    <CountBox label={t('statistics.atRiskNow')} value={noSla ? '–' : formatNumber(atRisk)} empty={!atRisk} tone="warn"
      line={t(noSla ? 'statistics.atRiskNow.noSla' : 'statistics.atRiskNow.line')} />
  )
}

/** The tickets open at the end of each day, week or month of the period. */
function StillOpen({ answer }: { answer: StatisticsOverview }) {
  const i18n = useI18n()
  const { t } = i18n
  const { bucket_size: size, buckets } = answer.over_time
  const title = t('statistics.stillOpen')
  const slots = buckets.map((bucket) => stillOpenSlot(bucket, size, answer.complete_from, i18n))
  const series: LineSeries[] = [
    { name: t('statistics.stillOpen.open'), colour: 1, line: true, values: buckets.map((bucket) => bucket.open_at_end ?? null) },
  ]
  return (
    <ChartCard title={title} line={t(`statistics.stillOpen.by.${size}`)} none={noneStillOpen(buckets, answer.complete_from, i18n)}
      slotHeading={t(`statistics.bucket.${size}`)} slots={slots} series={series}
      chart={<LineChart key={periodKey(answer.period)} name={title} series={series} slots={slots} />} />
  )
}

/** The tickets open now by how many days ago they were opened. */
function Ages({ answer }: { answer: StatisticsOverview }) {
  const i18n = useI18n()
  const { t } = i18n
  const title = t('statistics.age')
  const slots = answer.open_by_age.map((band) => ageSlot(band, i18n))
  const series: Series<number>[] = [
    { name: t('statistics.openNow'), colour: 1, values: answer.open_by_age.map(({ tickets }) => tickets) },
  ]
  return (
    <ChartCard title={title} line={t('statistics.age.line')} none={answer.open_now.tickets > 0 ? undefined : t('statistics.age.none')}
      slotHeading={t('statistics.age.opened')} slots={slots} series={series}
      chart={<ColumnChart name={title} series={series} slots={slots} allLabels />} />
  )
}

/** When the tickets of the period were opened, by day of the week and hour: in the table, a row for each hour. */
function Arrivals({ answer }: { answer: StatisticsOverview }) {
  const i18n = useI18n()
  const { t, locale } = i18n
  const title = t('statistics.arrivals')
  const days = answer.arrivals.map(({ day, by_hour: byHour }) => {
    const place = week.indexOf(day)
    return { name: dayName(place, locale), short: dayName(place, locale, 'short'), byHour }
  })
  const hours = days[0].byHour.map((_, hour) => hourWords(hour))
  return (
    <ChartCard title={title} line={t('statistics.arrivals.line')} none={noneOpened(answer, i18n)}
      slotHeading={t('statistics.arrivals.hour')} slots={hours.map((name) => ({ label: name, name }))}
      series={days.map(({ name, byHour }) => ({ name, colour: 1, values: byHour }))}
      chart={<WeekGrid name={title} days={days} hours={hours} counted={t('statistics.overTime.opened')} />} />
  )
}

/** The tickets opened in the period by one thing they have. */
function Breakdown({ answer, title, line, slotHeading, rows }: {
  answer: StatisticsOverview
  title: string
  line?: string
  slotHeading: string
  rows: { name: string; value: number }[]
}) {
  const i18n = useI18n()
  const { t } = i18n
  return (
    <BarCard title={title} line={line ?? t('statistics.openedInPeriod')} none={noneOpened(answer, i18n)}
      slotHeading={slotHeading} counted={t('statistics.overTime.opened')} rows={rows} />
  )
}
