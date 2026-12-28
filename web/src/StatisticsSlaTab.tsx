// The SLA tab of the statistics: the shares of first response and of solution deadlines met against
// the share to respect, over the period and through it, by priority and by customer; the open tickets by
// their nearest deadline and the deadlines missed; and the counts that say how the shares are to be read.
import type {
  Priority, SlaContent, SlaPriorityTimes, StatisticsChangedTickets, StatisticsQuery, StatisticsShare, StatisticsShareFigure, StatisticsSla,
  StatisticsSortedMessages,
} from './api/client'
import { Card } from './Card'
import type { LineSeries, Series } from './chart'
import { ChartCard } from './ChartCard'
import { CountBox } from './CountBox'
import { useCustomerReport, useTold } from './customerReport'
import { Change, FigureBox } from './FigureBox'
import { useI18n } from './i18n/context'
import { LineChart } from './LineChart'
import { PartBox } from './PartBox'
import { onlyOfTickets } from './route'
import { ShareCell, Verdict } from './ShareCell'
import { MissedDeadlines, OpenByDeadline } from './SlaDeadlines'
import { SlaSays } from './SlaParts'
import { timesOf, timeWords } from './slaWords'
import {
  bucketSlot, changeWords, dayWords, deadlinesChangeWords, overTimeWords, percentWords, periodKey, shareChangeWords, shareWords,
} from './statisticsWords'
import { Tag } from './Tag'
import { TimesNotTold, type WithTimes } from './TimesNotTold'
import { useFirstRows } from './useFirstRows'

type SlaWithTimes = WithTimes<StatisticsSla,
  'first_response' | 'solution' | 'met' | 'missed' | 'over_time' | 'by_priority' | 'by_customer' | 'now' | 'missed_deadlines' | 'inbox_sorted'>

const tellsDeadlines = (answer: StatisticsSla): answer is SlaWithTimes => answer.times_told

export function StatisticsSlaTab({ answer, query }: { answer: StatisticsSla; query: StatisticsQuery }) {
  const i18n = useI18n()
  const { t, formatNumber } = i18n
  const report = useCustomerReport()
  const told = useTold('sla')
  const changed = (
    <>
      <ChangedBox label={t('statistics.sla.priorityChanged')} figure={answer.priority_changed} />
      <ChangedBox label={t('statistics.sla.reopened')} figure={answer.reopened} />
    </>
  )
  if (!tellsDeadlines(answer)) {
    return (
      <>
        <div className="count-boxes">{changed}</div>
        <TimesNotTold />
      </>
    )
  }
  const { default_sla: defaultSla, first_response: first, solution } = answer
  const { bucket_size: size, buckets } = answer.over_time
  const title = t('statistics.sla.overTime')
  // What counts with no SLA too.
  const besideShares = (
    <>
      {changed}
      {told('inbox_sorted') && <InboxBox figure={answer.inbox_sorted} byTicket={onlyOfTickets(query)} />}
    </>
  )
  if (!defaultSla) {
    return (
      <>
        <div className="count-boxes">{besideShares}</div>
        {report ? <ReportedSla sla={null} /> : <Card title={title}><p className="empty">{t('statistics.sla.noSla')}</p></Card>}
      </>
    )
  }
  const share = `${formatNumber(answer.to_respect_percent)}%`
  const toRespect = t('statistics.sla.toRespect', { share })
  const none = first.of === 0 && solution.of === 0
  const slots = buckets.map((bucket) => bucketSlot(bucket, size, null, i18n))
  const line = (name: string, colour: Series['colour'], shares: StatisticsShare[]): LineSeries => ({
    name, colour, line: true,
    values: shares.map(({ percent }) => percent ?? null),
    words: shares.map((share) => shareWords(share, i18n)),
  })
  const series = [
    line(t('statistics.sla.firstResponse'), 1, buckets.map((bucket) => bucket.first_response)),
    line(t('statistics.sla.solution'), 2, buckets.map((bucket) => bucket.solution)),
  ]
  return (
    <>
      <div className="count-boxes">
        <ShareBox label={t('statistics.sla.firstResponses')} figure={first} toRespect={share} />
        <ShareBox label={t('statistics.sla.solutions')} figure={solution} toRespect={share} />
        <FigureBox label={t('statistics.sla.metInPeriod')} figure={answer.met} change={deadlinesChangeWords} />
        <FigureBox label={t('statistics.sla.missedInPeriod')} figure={answer.missed} change={deadlinesChangeWords} />
        {besideShares}
      </div>
      {report && <ReportedSla sla={report.sla} />}
      <ChartCard title={title} line={<>{toRespect}<br />{overTimeWords(answer.over_time, i18n)}</>}
        none={none ? t('statistics.sla.none') : undefined}
        slotHeading={t(`statistics.bucket.${size}`)} slots={slots} series={series}
        chart={<LineChart key={periodKey(answer.period)} name={title} series={series} slots={slots}
          against={{ percent: answer.to_respect_percent, words: toRespect }} />} />
      {told('now') && <OpenByDeadline now={answer.now} />}
      {!none && (
        <div className="share-cards">
          <ByPriority answer={answer} defaultSla={defaultSla} />
          {told('by_customer') && <ByCustomer customers={answer.by_customer} />}
        </div>
      )}
      <MissedDeadlines missed={answer.missed_deadlines} of={answer.missed.value} />
    </>
  )
}

/** A share in its box: how many of how many, whether it respects the one to respect, and its change. */
function ShareBox({ label, figure, toRespect }: { label: string; figure: StatisticsShareFigure; toRespect: string }) {
  const i18n = useI18n()
  const { t, rich, formatNumber } = i18n
  return (
    <CountBox label={label} value={percentWords(figure, i18n)} empty={figure.of === 0} line={(
      <>
        {figure.of === 0 ? t('statistics.sla.noneEndedInPeriod') : (
          rich(figure.respected ? 'statistics.sla.metRespected' : 'statistics.sla.metUnder', {
            met: formatNumber(figure.met), of: formatNumber(figure.of), share: toRespect,
            verdict: (inner) => <Verdict respected={figure.respected}>{inner}</Verdict>,
          })
        )}
        <br />
        <Change {...shareChangeWords(figure, i18n)} />
      </>
    )} />
  )
}

/** Tickets counted by a change in their history, and from which day those are known when not all are. */
function ChangedBox({ label, figure }: { label: string; figure: StatisticsChangedTickets }) {
  const i18n = useI18n()
  const { complete_from: known } = figure
  return (
    <CountBox label={label} value={i18n.formatNumber(figure.value)} empty={figure.value === 0} line={(
      <>
        {known && <>{i18n.t('statistics.sla.countedFrom', { day: dayWords(known, i18n.locale) })}<br /></>}
        <Change {...changeWords(figure, i18n)} />
      </>
    )} />
  )
}

/** The inbox messages sorted, as a share says them: those within the limit are the ones met. */
const asShare = ({ within, of, percent }: StatisticsSortedMessages) => ({ met: within, of, percent })

/** The share of the inbox messages sorted within the inbox time limit: how many of how many, and its change. */
function InboxBox({ figure, byTicket }: { figure: SlaWithTimes['inbox_sorted']; byTicket: boolean }) {
  const { t, formatNumber } = useI18n()
  return (
    <PartBox label={t('statistics.sla.inbox')} part={asShare(figure)} before={asShare(figure.before)}
      noneBefore="statistics.sla.inbox.noneBefore" how={(
        <>
          {figure.of === 0 ? t('statistics.sla.inbox.none')
            : t('statistics.sla.inbox.of', { within: formatNumber(figure.within), of: formatNumber(figure.of) })}
          {byTicket && <><br />{t('statistics.sla.inbox.ofTickets')}</>}
        </>
      )} />
  )
}

/** What the SLA of the customer a report is for says; the default's name, or that it was retired, is the help desk's. */
function ReportedSla({ sla }: { sla: SlaContent | null }) {
  const { t } = useI18n()
  return (
    <Card title={t('customer.sla')}>
      {sla ? <SlaSays content={sla} /> : <p>{t('customer.slaNoTimes')}</p>}
      <p className="hint">{t(sla ? 'statistics.report.slaNow' : 'statistics.report.noSlaNow')}</p>
    </Card>
  )
}

/** The priorities, each share beside the time the default SLA gives, or that of the customer a report is for. */
function ByPriority({ answer, defaultSla }: { answer: SlaWithTimes; defaultSla: NonNullable<StatisticsSla['default_sla']> }) {
  const { t, formatNumber } = useI18n()
  const report = useCustomerReport()
  const line = !report ? t('statistics.sla.byPriorityLine', { name: defaultSla.name })
    : t(report.sla ? 'statistics.report.byPriorityLine' : 'statistics.report.byPriorityNoSla')
  const timesGiven = (priority: Priority) => {
    if (!report) return defaultSla.times[priority] ?? {}
    return report.sla && timesOf(report.sla, priority)
  }
  return (
    <Card title={t('statistics.sla.byPriority')} line={line}>
      <div className="table-scroll">
        <table className="share-table">
          <thead>
            <tr>
              <th scope="col">{t('ticket.priority')}</th>
              <ShareHeadings />
            </tr>
          </thead>
          <tbody>
            {answer.by_priority.map(({ priority, first_response: first, solution, missed }) => {
              const times = timesGiven(priority)
              return (
                <tr key={priority}>
                  <th scope="row">{t(`priority.${priority}`)}</th>
                  <ShareCell share={first} toRespect={answer.to_respect_percent}>
                    {times && <GivenTime time={times.first_response} atAllHours={times.at_all_hours} />}
                  </ShareCell>
                  <ShareCell share={solution} toRespect={answer.to_respect_percent}>
                    {times && <GivenTime time={times.solution} atAllHours={times.at_all_hours} />}
                  </ShareCell>
                  <td className="figure">{formatNumber(missed)}</td>
                </tr>
              )
            })}
          </tbody>
        </table>
      </div>
    </Card>
  )
}

/** The time an SLA gives a priority: "in 4 hours". */
function GivenTime({ time, atAllHours = false }: { time: SlaPriorityTimes['solution']; atAllHours?: boolean }) {
  const i18n = useI18n()
  const { t } = i18n
  if (!time) return t('statistics.sla.noTime')
  return t(atAllHours ? 'statistics.sla.inTimeAtAllHours' : 'statistics.sla.inTime', { time: timeWords(time, i18n) })
}

/** The customers with a deadline that ended, each against its own share to respect. */
function ByCustomer({ customers }: { customers: SlaWithTimes['by_customer'] }) {
  const { t, formatNumber } = useI18n()
  // At first those with the most missed deadlines.
  const { shown, more } = useFirstRows(customers, 'statistics.sla.allCustomers')
  return (
    <Card title={t('statistics.sla.byCustomer')} line={t('statistics.sla.byCustomerLine')}>
      <div className="table-scroll">
        <table className="share-table">
          <thead>
            <tr>
              <th scope="col">{t('filters.customer')}</th>
              <ShareHeadings />
            </tr>
          </thead>
          <tbody>
            {shown.map((customer) => {
              const { id, name, own_sla: ownSla, to_respect_percent: toRespect } = customer
              return (
                <tr key={id}>
                  <th scope="row">
                    {name}
                    {ownSla && <> <Tag>{t('statistics.sla.ownSla', { name: ownSla })}</Tag></>}
                    <span className="chart-note">
                      {t('statistics.sla.toRespect', { share: `${formatNumber(toRespect)}%` })}
                    </span>
                  </th>
                  <ShareCell share={customer.first_response} toRespect={toRespect} />
                  <ShareCell share={customer.solution} toRespect={toRespect} />
                  <td className="figure">{formatNumber(customer.missed)}</td>
                </tr>
              )
            })}
          </tbody>
        </table>
      </div>
      {more}
    </Card>
  )
}

function ShareHeadings() {
  const { t } = useI18n()
  return (
    <>
      <th scope="col">{t('statistics.sla.firstResponse')}</th>
      <th scope="col">{t('statistics.sla.solution')}</th>
      <th scope="col" className="figure">{t('statistics.sla.missed')}</th>
    </>
  )
}
