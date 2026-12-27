// The SLA tab of the statistics: the shares of first response and of solution deadlines met against
// the share to respect, over the period and through it, by priority and by customer; the open tickets by
// their nearest deadline and the deadlines missed; and the counts that say how the shares are to be read.
import type { ReactNode } from 'react'
import type {
  SlaPriorityTimes, StatisticsChangedTickets, StatisticsQuery, StatisticsShare, StatisticsShareFigure, StatisticsSla,
} from './api/client'
import { Card } from './Card'
import type { LineSeries, Series } from './chart'
import { ChartCard } from './ChartCard'
import { CountBox } from './CountBox'
import { Change, FigureBox } from './FigureBox'
import { useI18n } from './i18n/context'
import { LineChart } from './LineChart'
import { MeasureBar } from './MeasureBar'
import { MissedDeadlines, OpenByDeadline } from './SlaDeadlines'
import { timeWords } from './slaWords'
import {
  bucketSlot, changeWords, dayWords, deadlinesChangeWords, metWords, overTimeWords, percentWords, periodKey, shareChangeWords, shareWords,
} from './statisticsWords'
import { Tag } from './Tag'
import { useFirstRows } from './useFirstRows'

export function StatisticsSlaTab({ answer, query }: { answer: StatisticsSla; query: StatisticsQuery }) {
  const i18n = useI18n()
  const { t, formatNumber } = i18n
  const { default_sla: defaultSla, first_response: first, solution } = answer
  const { bucket_size: size, buckets } = answer.over_time
  const title = t('statistics.sla.overTime')
  // What counts with no SLA too.
  const besideShares = (
    <>
      <ChangedBox label={t('statistics.sla.priorityChanged')} figure={answer.priority_changed} from={answer.period.from} />
      <ChangedBox label={t('statistics.sla.reopened')} figure={answer.reopened} from={answer.period.from} />
      <InboxBox figure={answer.inbox_sorted} byTicket={Boolean(query.topic || query.priority || query.origin)} />
    </>
  )
  if (!defaultSla) {
    return (
      <>
        <div className="count-boxes">{besideShares}</div>
        <Card title={title}><p className="empty">{t('statistics.sla.noSla')}</p></Card>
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
      <ChartCard title={title} line={<>{toRespect}<br />{overTimeWords(answer.over_time, i18n)}</>}
        none={none ? t('statistics.sla.none') : undefined}
        slotHeading={t(`statistics.bucket.${size}`)} slots={slots} series={series}
        chart={<LineChart key={periodKey(answer.period)} name={title} series={series} slots={slots}
          against={{ percent: answer.to_respect_percent, words: toRespect }} />} />
      <OpenByDeadline now={answer.now} />
      {!none && (
        <div className="share-cards">
          <ByPriority answer={answer} defaultSla={defaultSla} />
          <ByCustomer customers={answer.by_customer} />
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

/** Tickets counted by a change in their history, and from which day those are known when not since `from`. */
function ChangedBox({ label, figure, from }: { label: string; figure: StatisticsChangedTickets; from: string }) {
  const i18n = useI18n()
  const { complete_from: known } = figure
  return (
    <CountBox label={label} value={i18n.formatNumber(figure.value)} empty={figure.value === 0} line={(
      <>
        {known && known > from && <>{i18n.t('statistics.sla.countedFrom', { day: dayWords(known, i18n.locale) })}<br /></>}
        <Change {...changeWords(figure, i18n)} />
      </>
    )} />
  )
}

/** The share of the inbox messages sorted within the inbox time limit: how many of how many, and its change. */
function InboxBox({ figure, byTicket }: { figure: StatisticsSla['inbox_sorted']; byTicket: boolean }) {
  const i18n = useI18n()
  const { t, formatNumber } = i18n
  const asShare = ({ within, of, percent }: Omit<typeof figure, 'before'>) => ({ met: within, of, percent })
  const share = asShare(figure)
  const change = shareChangeWords({ ...share, before: asShare(figure.before) }, i18n, 'statistics.sla.inbox.noneBefore')
  return (
    <CountBox label={t('statistics.sla.inbox')} value={percentWords(share, i18n)} empty={figure.of === 0} line={(
      <>
        {figure.of === 0 ? t('statistics.sla.inbox.none')
          : t('statistics.sla.inbox.of', { within: formatNumber(figure.within), of: formatNumber(figure.of) })}
        {byTicket && <><br />{t('statistics.sla.inbox.ofTickets')}</>}
        <br />
        <Change {...change} />
      </>
    )} />
  )
}

/** Whether a share is at least the one to respect: a tick or an arrow down, with the words that say it. */
function Verdict({ respected, children }: { respected: StatisticsShare['respected']; children: ReactNode }) {
  return (
    <span className={respected ? 'verdict respected' : 'verdict under'}>
      <svg viewBox="0 0 16 16" width="13" height="13" aria-hidden="true" focusable="false" fill="none"
        stroke="currentColor" strokeWidth="2.2" strokeLinecap="round" strokeLinejoin="round">
        <path d={respected ? 'M3 8.5 6.5 12 13 4.5' : 'M8 3v10M4 9l4 4 4-4'} />
      </svg>
      {children}
    </span>
  )
}

/** The priorities, each share beside the time the default SLA gives. */
function ByPriority({ answer, defaultSla }: { answer: StatisticsSla; defaultSla: NonNullable<StatisticsSla['default_sla']> }) {
  const { t, formatNumber } = useI18n()
  return (
    <Card title={t('statistics.sla.byPriority')} line={t('statistics.sla.byPriorityLine', { name: defaultSla.name })}>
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
              const times = defaultSla.times[priority]
              return (
                <tr key={priority}>
                  <th scope="row">{t(`priority.${priority}`)}</th>
                  <ShareCell share={first} toRespect={answer.to_respect_percent}>
                    <GivenTime time={times?.first_response} atAllHours={times?.at_all_hours} />
                  </ShareCell>
                  <ShareCell share={solution} toRespect={answer.to_respect_percent}>
                    <GivenTime time={times?.solution} atAllHours={times?.at_all_hours} />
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

/** The time the default SLA gives a priority: "in 4 hours". */
function GivenTime({ time, atAllHours = false }: { time: SlaPriorityTimes['solution']; atAllHours?: boolean }) {
  const i18n = useI18n()
  const { t } = i18n
  if (!time) return t('statistics.sla.noTime')
  return t(atAllHours ? 'statistics.sla.inTimeAtAllHours' : 'statistics.sla.inTime', { time: timeWords(time, i18n) })
}

/** The customers with a deadline that ended, each against its own share to respect. */
function ByCustomer({ customers }: { customers: StatisticsSla['by_customer'] }) {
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

/** A share as a bar with a mark at the one to respect, its words, and what `children` add under it. */
function ShareCell({ share, toRespect, children }: { share: StatisticsShare; toRespect: number; children?: ReactNode }) {
  const i18n = useI18n()
  const { t } = i18n
  return (
    <td>
      {share.of === 0 ? <span className="muted">{t('statistics.sla.noneEnded')}</span> : (
        <span className={share.respected ? 'share respected' : 'share under'}>
          <MeasureBar fill={(share.percent ?? 0) / 100} mark={toRespect / 100} />
          <strong>{percentWords(share, i18n)}</strong>
          {!share.respected && <Verdict respected={false}><span className="visually-hidden">{t('statistics.sla.under')}</span></Verdict>}
        </span>
      )}
      {share.of > 0 && <span className="chart-note">{metWords(share, i18n)}</span>}
      {children && <span className="chart-note">{children}</span>}
    </td>
  )
}
