// The deadlines of tickets one by one, on the SLA tab of the statistics: the open tickets by their
// nearest one, and those missed in the period with by how much. Each leads to its ticket on the bench.
import type { StatisticsSla, TicketDeadline } from './api/client'
import { Card } from './Card'
import { useCustomerReport } from './customerReport'
import { dueWords, lateWords, standings } from './deadlineWords'
import { useI18n } from './i18n/context'
import { Instant } from './Instant'
import { PageLink } from './PageLink'
import { useOnPaper } from './paper'
import { ticketHref } from './route'
import { StandingTag } from './StandingTag'
import { useFirstRows } from './useFirstRows'
import { useNow } from './useNow'

const kinds = { first_response: 'statistics.sla.firstResponse', solution: 'statistics.sla.solution' } as const

/** Where a deadline stands: an icon and its word. */
function DeadlineTag({ state }: { state: TicketDeadline['state'] }) {
  const { t } = useI18n()
  return <StandingTag standing={standings[state]}>{t(`deadline.${state}`)}</StandingTag>
}

/** Which deadline it is and when it is due, or was, its exact time when pressed; or that it is stopped. */
function Due({ deadline }: { deadline: TicketDeadline }) {
  const i18n = useI18n()
  const now = useNow()
  const { t, rich } = i18n
  const { due_at: at, state } = deadline
  const named = t(kinds[deadline.kind])
  if (!at) return t('statistics.sla.timeStopped', { deadline: named })
  return rich(state === 'missed' ? 'statistics.sla.wasDue' : 'statistics.sla.due', {
    deadline: named, when: <Instant at={at}>{dueWords(at, now, i18n)}</Instant>,
  })
}

function TicketLink({ number, title }: { number: number; title: string }) {
  return <PageLink href={ticketHref(number)}><span className="number">#{number}</span> {title}</PageLink>
}

/** The open tickets with a deadline that has not ended, whatever the period, the nearest first. */
export function OpenByDeadline({ now }: { now: NonNullable<StatisticsSla['now']> }) {
  const { t, formatNumber } = useI18n()
  const { shown, more } = useFirstRows(now.tickets, 'statistics.sla.allNow', { of: now.of, ofTickets: true })
  const listed = now.tickets.length
  const onPaper = useOnPaper()
  return (
    <Card title={t('statistics.sla.now')} line={t('statistics.sla.nowLine')}>
      {listed === 0 ? <p className="empty">{t('statistics.sla.nowNone')}</p> : (
        <ul className="deadline-rows">
          {shown.map(({ number, title, customer_name: customer, priority, deadline }) => (
            <li key={number}>
              <DeadlineTag state={deadline.state} />
              <div>
                <TicketLink number={number} title={title} />
                <p className="chart-note">{t('statistics.sla.ticketOf', { customer, priority: t(`priority.${priority}`) })}</p>
              </div>
              <span><Due deadline={deadline} /></span>
            </li>
          ))}
        </ul>
      )}
      {more}
      {!onPaper && now.of > listed && (
        <p className="hint">{t('statistics.sla.nowCut', { listed: formatNumber(listed), of: formatNumber(now.of) })}</p>
      )}
    </Card>
  )
}

/** The deadlines missed in the period, the most late first; `of`: how many there are in all. */
export function MissedDeadlines({ missed, of }: { missed: NonNullable<StatisticsSla['missed_deadlines']>; of: number }) {
  const i18n = useI18n()
  const { t, formatNumber } = i18n
  const { shown, more } = useFirstRows(missed, 'statistics.sla.allMissed', { first: 'statistics.firstRowsFeminine', of, ofTickets: true })
  const listed = missed.length
  const onPaper = useOnPaper()
  const forCustomer = useCustomerReport() !== null
  const title = t('statistics.sla.missedDeadlines')
  if (listed === 0) return <Card title={title}><p className="empty">{t('statistics.sla.missedNone')}</p></Card>
  return (
    <Card title={title} line={t('statistics.sla.missedLine')}>
      <div className="table-scroll">
        <table className="share-table missed-deadlines">
          <thead>
            <tr>
              <th scope="col">{t('statistics.sla.ticket')}</th>
              {!forCustomer && <th scope="col">{t('filters.customer')}</th>}
              <th scope="col">{t('ticket.priority')}</th>
              <th scope="col">{t('statistics.sla.deadline')}</th>
              <th scope="col" className="figure">{t('statistics.sla.lateBy')}</th>
            </tr>
          </thead>
          <tbody>
            {shown.map((deadline) => (
              // A ticket can have missed several of a kind, each due at an instant of its own.
              <tr key={`${deadline.ticket_number} ${deadline.kind} ${deadline.due_at}`}>
                <th scope="row">
                  {/* Requesters never see a parent ticket, whose title can name other customers. */}
                  <TicketLink number={deadline.ticket_number}
                    title={forCustomer && deadline.parent ? t('statistics.report.noTitle') : deadline.title} />
                </th>
                {!forCustomer && <td>{deadline.customer_name}</td>}
                <td>{t(`priority.${deadline.priority}`)}</td>
                <td>{t(kinds[deadline.kind])}</td>
                <td className="figure">
                  {lateWords(deadline, i18n)}
                  {deadline.at_all_hours && <span className="chart-note">{t('statistics.sla.lateByTheClock')}</span>}
                  {!deadline.ended_at && <span className="chart-note">{t('statistics.sla.lateSoFar')}</span>}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      {more}
      {!onPaper && of > listed && (
        <p className="hint">{t('statistics.sla.missedCut', { listed: formatNumber(listed), of: formatNumber(of) })}</p>
      )}
    </Card>
  )
}
