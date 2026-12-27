// The deadlines of tickets one by one, on the SLA tab of the statistics: the open tickets by their
// nearest one, and those missed in the period with by how much. Each leads to its ticket on the bench.
import type { StatisticsSla, TicketDeadline } from './api/client'
import { Card } from './Card'
import { dueWords, lateWords } from './deadlineWords'
import { useI18n } from './i18n/context'
import { Instant } from './Instant'
import { ticketHref } from './route'
import { StandingIcon } from './StandingIcon'
import { Tag } from './Tag'
import { useFirstRows } from './useFirstRows'
import { useNow } from './useNow'

const tones = { running: undefined, at_risk: 'warn', missed: 'danger', stopped: 'ended', met: undefined } as const
const icons = { running: 'running', at_risk: 'near', missed: 'past', stopped: 'stopped', met: 'met' } as const
const kinds = { first_response: 'statistics.sla.firstResponse', solution: 'statistics.sla.solution' } as const

/** Where a deadline stands: an icon and its word. */
function DeadlineTag({ state }: { state: TicketDeadline['state'] }) {
  const { t } = useI18n()
  return (
    <Tag tone={tones[state]}>
      <span className="standing"><StandingIcon standing={icons[state]} />{t(`deadline.${state}`)}</span>
    </Tag>
  )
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
  return <a href={ticketHref(number)}><span className="number">#{number}</span> {title}</a>
}

/** The open tickets with a deadline that has not ended, whatever the period, the nearest first. */
export function OpenByDeadline({ now }: { now: StatisticsSla['now'] }) {
  const { t, formatNumber } = useI18n()
  const { shown, more } = useFirstRows(now.tickets, 'statistics.sla.allNow')
  const listed = now.tickets.length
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
      {now.of > listed && (
        <p className="hint">{t('statistics.sla.nowCut', { listed: formatNumber(listed), of: formatNumber(now.of) })}</p>
      )}
    </Card>
  )
}

/** The deadlines missed in the period, the most late first; `of`: how many there are in all. */
export function MissedDeadlines({ missed, of }: { missed: StatisticsSla['missed_deadlines']; of: number }) {
  const i18n = useI18n()
  const { t, formatNumber } = i18n
  const { shown, more } = useFirstRows(missed, 'statistics.sla.allMissed')
  const listed = missed.length
  const title = t('statistics.sla.missedDeadlines')
  if (listed === 0) return <Card title={title}><p className="empty">{t('statistics.sla.missedNone')}</p></Card>
  return (
    <Card title={title} line={t('statistics.sla.missedLine')}>
      <div className="table-scroll">
        <table className="share-table missed-deadlines">
          <thead>
            <tr>
              <th scope="col">{t('statistics.sla.ticket')}</th>
              <th scope="col">{t('filters.customer')}</th>
              <th scope="col">{t('ticket.priority')}</th>
              <th scope="col">{t('statistics.sla.deadline')}</th>
              <th scope="col" className="figure">{t('statistics.sla.lateBy')}</th>
            </tr>
          </thead>
          <tbody>
            {shown.map((deadline) => (
              // A ticket can have missed several of a kind, each due at an instant of its own.
              <tr key={`${deadline.ticket_number} ${deadline.kind} ${deadline.due_at}`}>
                <th scope="row"><TicketLink number={deadline.ticket_number} title={deadline.title} /></th>
                <td>{deadline.customer_name}</td>
                <td>{t(`priority.${deadline.priority}`)}</td>
                <td>{t(kinds[deadline.kind])}</td>
                <td className="figure">
                  {lateWords(deadline, i18n)}
                  {!deadline.ended_at && <span className="chart-note">{t('statistics.sla.lateSoFar')}</span>}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      {more}
      {of > listed && (
        <p className="hint">{t('statistics.sla.missedCut', { listed: formatNumber(listed), of: formatNumber(of) })}</p>
      )}
    </Card>
  )
}
