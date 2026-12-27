// The Customers and assets tab of the statistics: who and what takes the work. Each customer with its
// tickets, its usual time to the solution and its share of deadlines met, in a row that filters the page
// on it; the tickets opened by topic; and the requesters and the assets with the most tickets.
import { useId, type ReactNode } from 'react'
import type { StatisticsCustomers, StatisticsPartOfOpened, StatisticsQuery } from './api/client'
import { BarCard } from './BarCard'
import { Card } from './Card'
import { DepartedMarker } from './DepartedMarker'
import { durationWords, solutionsLeftOutWords } from './durationWords'
import { FigureBox } from './FigureBox'
import { useI18n } from './i18n/context'
import { inLocale } from './i18n/locale'
import { MeasureBar } from './MeasureBar'
import { PartBox } from './PartBox'
import { requesterLabel } from './people'
import { assetHref, requesterHref } from './route'
import { ShareCell } from './ShareCell'
import type { OnCustomer } from './statisticsTabs'
import { Tag } from './Tag'
import { useFirstRows } from './useFirstRows'

export function StatisticsCustomersTab({ answer, query, onCustomer }: {
  answer: StatisticsCustomers
  query: StatisticsQuery
  onCustomer: OnCustomer
}) {
  const i18n = useI18n()
  const { t } = i18n
  const leftOut = solutionsLeftOutWords(answer.solutions_left_out, i18n)
  return (
    <>
      <div className="count-boxes">
        <FigureBox label={t('statistics.customers.withTicket')} figure={answer.with_ticket} />
        <OpenedBox label={t('statistics.customers.withAsset')} figure={answer.with_asset} />
        <OpenedBox label={t('statistics.customers.fromPortal')} figure={answer.from_portal} />
        <OpenedBox label={t('statistics.customers.fromAddons')} figure={answer.from_addons} />
      </div>
      <p className="muted">{t('statistics.customers.line')}</p>
      {leftOut.length > 0 && <p className="notice">{leftOut.join(' ')}</p>}
      <Customers answer={answer} filtered={query.customer} onCustomer={onCustomer} />
      <div className="share-cards">
        <Topics rows={answer.by_topic} />
        <Requesters answer={answer.requesters} />
      </div>
      <Assets answer={answer.assets} />
    </>
  )
}

const asShare = ({ tickets, of, percent }: Pick<StatisticsPartOfOpened, 'tickets' | 'of' | 'percent'>) =>
  ({ met: tickets, of, percent })

/** A part of the tickets opened in the period: the share, how many of how many, and its change. */
function OpenedBox({ label, figure }: { label: string; figure: StatisticsPartOfOpened }) {
  const { t, formatNumber } = useI18n()
  return (
    <PartBox label={label} part={asShare(figure)} before={asShare(figure.before)}
      noneBefore="statistics.customers.noneOpenedBefore"
      how={figure.of === 0 ? t('statistics.noneOpened')
        : t('statistics.customers.ofOpened', { tickets: formatNumber(figure.tickets), of: formatNumber(figure.of) })} />
  )
}

/**
 * The customers there is something to tell of. The name of each is a link that covers its row: to the page
 * filtered on it, or back to every customer from the one the page is `filtered` on, so that the row
 * chosen keeps the keyboard's focus.
 */
function Customers({ answer, filtered, onCustomer }: {
  answer: StatisticsCustomers
  filtered: string | undefined
  onCustomer: OnCustomer
}) {
  const i18n = useI18n()
  const { t, formatNumber } = i18n
  const line = useId()
  const { by_customer: customers, hours } = answer
  const { shown, more } = useFirstRows(customers, 'statistics.sla.allCustomers')
  const title = t('statistics.customers.byCustomer')
  if (customers.length === 0) return <Card title={title}><p className="empty">{t('statistics.customers.noCustomer')}</p></Card>
  const most = Math.max(...customers.map(({ opened }) => opened))
  return (
    <Card title={title}
      line={<span id={line}>{t(filtered ? 'statistics.customers.byCustomerFiltered' : 'statistics.customers.byCustomerLine')}</span>}>
      <div className="table-scroll">
        <table className="share-table filter-rows">
          <thead>
            <tr>
              <th scope="col">{t('filters.customer')}</th>
              <th scope="col">{t('statistics.overTime.opened')}</th>
              <th scope="col" className="figure">{t('statistics.overTime.resolved')}</th>
              <th scope="col" className="figure">{t('statistics.openNow')}</th>
              <th scope="col" className="figure">{t('statistics.times.solutionMedian')}</th>
              <th scope="col">{t('statistics.sla.metInPeriod')}</th>
            </tr>
          </thead>
          <tbody>
            {shown.map(({ id, name, offboarded, opened, resolved, open_now: open, solution, deadlines, to_respect_percent: toRespect }) => (
              <tr key={id}>
                <th scope="row">
                  <a href={onCustomer(id === filtered ? '' : id)} aria-current={id === filtered || undefined} aria-describedby={line}>{name}</a>
                  {offboarded && <> <Tag tone="ended">{t('marker.offboarded')}</Tag></>}
                </th>
                <CountCell count={opened} most={most} />
                <td className="figure">{formatNumber(resolved)}</td>
                <td className="figure">{formatNumber(open)}</td>
                <td className="figure">
                  {durationWords(solution.median_seconds, solution.day_seconds, i18n, hours.day_seconds)}
                  {solution.tickets > 0 && <span className="chart-note">{t('statistics.times.ofTickets', { count: solution.tickets })}</span>}
                </td>
                <ShareCell share={deadlines} toRespect={toRespect} />
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      {more}
    </Card>
  )
}

/** A count beside a bar against the most of its column. */
function CountCell({ count, most }: { count: number; most: number }) {
  const { formatNumber } = useI18n()
  return (
    <td>
      <span className="share">
        <MeasureBar fill={most > 0 ? count / most : 0} />
        <strong>{formatNumber(count)}</strong>
      </span>
    </td>
  )
}

/** The tickets opened by the topic they have now, retired topics too. */
function Topics({ rows }: { rows: StatisticsCustomers['by_topic'] }) {
  const { t, locale } = useI18n()
  const { shown, more } = useFirstRows(rows, 'statistics.times.allTopics')
  const name = (topic: (typeof rows)[number]['topic']) => {
    if (!topic) return t('statistics.times.noTopic')
    const path = inLocale(topic.path, locale)
    return topic.retired_at ? t('ticket.topicRetired', { name: path }) : path
  }
  return (
    <BarCard title={t('statistics.customers.byTopic')} line={t('statistics.customers.byTopicLine')}
      none={rows.length > 0 ? undefined : t('statistics.noneOpened')}
      slotHeading={t('filters.topic')} counted={t('statistics.times.tickets')} more={more}
      rows={shown.map(({ topic, tickets }) => ({ name: name(topic), value: tickets }))} />
  )
}

function Requesters({ answer: { of, requesters } }: { answer: StatisticsCustomers['requesters'] }) {
  const { t } = useI18n()
  const { shown, more } = useFirstRows(requesters, 'statistics.customers.allRequesters')
  return (
    <MostTickets title={t('statistics.customers.requesters')} line={t('statistics.customers.openedLine')}
      none={t('statistics.customers.noRequester')} headings={[t('statistics.customers.requester'), t('filters.customer')]}
      most={requesters[0]?.tickets ?? 0} listed={requesters.length} of={of} more={more}
      rows={shown.map(({ id, name, address, departed, customer_name: customer, tickets }) => ({
        id, tickets, cells: [customer],
        name: <><a href={requesterHref(id)}>{requesterLabel(t, name, address)}</a>{departed && <DepartedMarker />}</>,
      }))} />
  )
}

function Assets({ answer: { of, assets } }: { answer: StatisticsCustomers['assets'] }) {
  const { t } = useI18n()
  const { shown, more } = useFirstRows(assets, 'statistics.customers.allAssets')
  return (
    <MostTickets title={t('statistics.customers.assets')} line={t('statistics.customers.assetsLine')}
      none={t('statistics.customers.noAsset')}
      headings={[t('statistics.customers.asset'), t('statistics.customers.kind'), t('filters.customer')]}
      most={assets[0]?.tickets ?? 0} listed={assets.length} of={of} more={more}
      rows={shown.map(({ id, name, kind, retired, customer_name: customer, tickets }) => ({
        id, tickets, cells: [kind, customer],
        name: <><a href={assetHref(id)}>{name}</a>{retired && <> <Tag tone="ended">{t('marker.retired')}</Tag></>}</>,
      }))} />
  )
}

/**
 * Who or what had the most tickets, a row each, with the count last, in a column of its own. `headings`:
 * those of the other columns. `most`: the count of the first. `listed`: how many the core listed, of the
 * `of` there are.
 */
function MostTickets({ title, line, none, headings, rows, most, listed, of, more }: {
  title: string
  line: string
  none: string
  headings: string[]
  rows: { id: string; name: ReactNode; cells: string[]; tickets: number }[]
  most: number
  listed: number
  of: number
  more: ReactNode
}) {
  const { t, formatNumber } = useI18n()
  if (listed === 0) return <Card title={title}><p className="empty">{none}</p></Card>
  return (
    <Card title={title} line={line}>
      <div className="table-scroll">
        <table className="share-table most-tickets">
          <thead>
            <tr>
              {headings.map((heading) => <th key={heading} scope="col">{heading}</th>)}
              <th scope="col">{t('statistics.times.tickets')}</th>
            </tr>
          </thead>
          <tbody>
            {rows.map(({ id, name, cells, tickets }) => (
              <tr key={id}>
                <th scope="row">{name}</th>
                {cells.map((cell, i) => <td key={headings[i + 1]}>{cell}</td>)}
                <CountCell count={tickets} most={most} />
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      {more}
      {of > listed && (
        <p className="hint">{t('statistics.customers.cut', { listed: formatNumber(listed), of: formatNumber(of) })}</p>
      )}
    </Card>
  )
}
