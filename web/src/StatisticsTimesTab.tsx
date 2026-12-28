// The Times tab of the statistics: how long the first response and the solution take, as the time in
// the middle and the one nine tickets in ten stay within, by bands of duration, by priority and by
// topic; where the time to the solution goes; and the tickets resolved with a single reply.
import type { ReactNode } from 'react'
import type { StatisticsTicketsInBand, StatisticsTime, StatisticsTimes } from './api/client'
import { BarCard } from './BarCard'
import { Card } from './Card'
import type { Series } from './chart'
import { ChartCard } from './ChartCard'
import { ColumnChart } from './ColumnChart'
import { CountBox } from './CountBox'
import { bandSlot, durationWords, hoursWords, noTimeWords, partWords } from './durationWords'
import { Change } from './FigureBox'
import { useI18n } from './i18n/context'
import { MeasureBar } from './MeasureBar'
import { percentWords, shareChangeWords, ticketsShare } from './statisticsWords'
import { TimeBox, TimesLeftOut } from './TimeBox'
import { TimesNotTold, type WithTimes } from './TimesNotTold'
import { TopicPath } from './TopicPicker'
import { useFirstRows } from './useFirstRows'

type AllTimes = WithTimes<StatisticsTimes,
  'hours' | 'first_response' | 'solution' | 'first_response_bands' | 'solution_bands' | 'time_spent' | 'by_priority' | 'by_topic'>

const tellsTimes = (answer: StatisticsTimes): answer is AllTimes => answer.times_told

export function StatisticsTimesTab({ answer }: { answer: StatisticsTimes }) {
  if (tellsTimes(answer)) return <Times answer={answer} />
  return (
    <>
      <div className="count-boxes"><SingleReplyBox figure={answer.single_reply} /></div>
      <TimesNotTold />
    </>
  )
}

function Times({ answer }: { answer: AllTimes }) {
  const i18n = useI18n()
  const { t } = i18n
  const { first_response: first, solution, hours } = answer
  const usual = hours.day_seconds ?? null
  const none = noTimeWords([first, solution], t('statistics.times.none'), i18n)
  const topics = answer.by_topic.map((row): TimesRow => ({
    ...row, key: row.topic?.id ?? '', name: row.topic ? <TopicPath topic={row.topic} /> : t('statistics.times.noTopic'),
  }))
  const firstTopics = useFirstRows(topics, 'statistics.times.allTopics')
  return (
    <>
      <div className="count-boxes">
        <TimeBox of="firstResponse" told="median" figure={first} hours={hours} />
        <TimeBox of="firstResponse" told="nine" figure={first} hours={hours} />
        <TimeBox of="solution" told="median" figure={solution} hours={hours} />
        <TimeBox of="solution" told="nine" figure={solution} hours={hours} />
        <SingleReplyBox figure={answer.single_reply} />
      </div>
      <TimesLeftOut first={first} solution={solution} />
      <p className="muted">{t('statistics.times.line')}</p>
      <div className="share-cards">
        <Bands title={t('statistics.times.wait')} line={t('statistics.times.waitLine')} bands={answer.first_response_bands}
          none={noTimeWords([first], t('statistics.times.waitNone'), i18n)} />
        <Bands title={t('statistics.times.solution')} line={t('statistics.times.solutionLine')} bands={answer.solution_bands}
          none={noTimeWords([solution], t('statistics.times.solutionNone'), i18n)} />
      </div>
      <TimeSpent spent={answer.time_spent} />
      <TimesTable title={t('statistics.times.byPriority')} line={t('statistics.times.byPriorityLine')} heading={t('ticket.priority')}
        usual={usual} none={none}
        rows={answer.by_priority.map((row) => ({ ...row, key: row.priority, name: t(`priority.${row.priority}`) }))} />
      <TimesTable title={t('statistics.times.byTopic')} line={t('statistics.times.byTopicLine')} heading={t('filters.topic')}
        usual={usual} none={none} rows={topics} shown={firstTopics.shown} more={firstTopics.more} />
    </>
  )
}

/** The tickets resolved with one reply alone, of those resolved with any. */
function SingleReplyBox({ figure }: { figure: StatisticsTimes['single_reply'] }) {
  const i18n = useI18n()
  const { t, formatNumber } = i18n
  const change = figure.before
    ? shareChangeWords({ ...ticketsShare(figure), before: ticketsShare(figure.before) }, i18n, 'statistics.times.singleReplyNoneBefore')
    : { arrow: null, words: t('statistics.change.unknown') }
  return (
    <CountBox label={t('statistics.times.singleReply')} value={percentWords(ticketsShare(figure), i18n)} empty={figure.of === 0} line={(
      <>
        {figure.of === 0 ? t('statistics.times.singleReplyNone')
          : t('statistics.times.singleReplyOf', { tickets: formatNumber(figure.tickets), of: formatNumber(figure.of) })}
        <br />
        <Change {...change} />
      </>
    )} />
  )
}

/** The tickets of the period by how long they took. */
function Bands({ title, line, none, bands }: {
  title: string
  line: string
  none: string | undefined
  bands: StatisticsTicketsInBand[]
}) {
  const i18n = useI18n()
  const { t } = i18n
  const slots = bands.map((band) => bandSlot(band, i18n))
  const series: Series<number>[] = [
    { name: t('statistics.times.tickets'), colour: 1, values: bands.map(({ tickets }) => tickets) },
  ]
  return (
    <ChartCard title={title} line={line} none={none} slotHeading={t('statistics.times.time')} slots={slots} series={series}
      chart={<ColumnChart name={title} series={series} slots={slots} allLabels />} />
  )
}

/** The time to the solution, split into what the tickets were worked on and what they waited for. */
function TimeSpent({ spent: { whole_seconds: whole, parts } }: { spent: AllTimes['time_spent'] }) {
  const i18n = useI18n()
  const { t } = i18n
  return (
    <BarCard title={t('statistics.times.spent')} line={t('statistics.times.spentLine', { time: hoursWords(whole, i18n) })}
      none={whole > 0 ? undefined : t('statistics.times.spentNone')}
      slotHeading={t('statistics.times.spent')} counted={t('statistics.times.time')}
      rows={parts.map((part) => ({
        name: t(part.spent === 'worked_on' ? 'statistics.times.spent.worked_on' : `waitingReason.${part.spent}`),
        value: part.seconds,
        words: partWords(part, i18n),
      }))} />
  )
}

interface TimesRow {
  key: string
  name: ReactNode
  first_response: StatisticsTime
  solution: StatisticsTime
}

/**
 * The times of some tickets a row, each beside a bar against the longest of its column. `usual`: what a
 * day is worth on the page. `none`: what is said in the table's place where no row has a time. `shown`:
 * the rows in the table, when not all, and `more` the button for the others.
 */
function TimesTable({ title, line, heading, usual, none, rows, shown = rows, more }: {
  title: string
  line: string
  heading: string
  usual: number | null
  none: string | undefined
  rows: TimesRow[]
  shown?: TimesRow[]
  more?: ReactNode
}) {
  const i18n = useI18n()
  const { t } = i18n
  if (none) return <Card title={title}><p className="empty">{none}</p></Card>
  const longest = (of: 'first_response' | 'solution') => Math.max(...rows.map((row) => row[of].median_seconds ?? 0))
  const cell = (time: StatisticsTime, most: number) => (
    <td>
      <span className="share">
        <MeasureBar fill={most > 0 ? (time.median_seconds ?? 0) / most : 0} />
        <strong>{durationWords(time.median_seconds, time.day_seconds, i18n, usual)}</strong>
      </span>
      <span className="chart-note">{t('statistics.times.ofTickets', { count: time.tickets })}</span>
    </td>
  )
  return (
    <Card title={title} line={line}>
      <div className="table-scroll">
        <table className="share-table">
          <thead>
            <tr>
              <th scope="col">{heading}</th>
              <th scope="col">{t('statistics.times.firstResponseMedian')}</th>
              <th scope="col">{t('statistics.times.solutionMedian')}</th>
              <th scope="col" className="figure">{t('statistics.times.solutionNine')}</th>
            </tr>
          </thead>
          <tbody>
            {shown.map((row) => (
              <tr key={row.key}>
                <th scope="row">{row.name}</th>
                {cell(row.first_response, longest('first_response'))}
                {cell(row.solution, longest('solution'))}
                <td className="figure">{durationWords(row.solution.nine_in_ten_seconds, row.solution.day_seconds, i18n, usual)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      {more}
    </Card>
  )
}
