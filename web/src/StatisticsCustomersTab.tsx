// The Customers and assets tab of the statistics: who and what takes the work. Each customer with its
// tickets, its usual time to the solution and its share of deadlines met, in a row that filters the page
// on it; the tickets opened by topic; and the requesters and the assets with the most tickets.
import { useId, type ReactNode } from 'react'
import type { StatisticsCustomers, StatisticsPartOfOpenedFigure, StatisticsQuery } from './api/client'
import { BarCard } from './BarCard'
import { Card } from './Card'
import { useCustomerReport, useTold } from './customerReport'
import { DepartedMarker } from './DepartedMarker'
import { durationWords, solutionsLeftOutWords } from './durationWords'
import { FigureBox } from './FigureBox'
import { useI18n } from './i18n/context'
import { inLocale } from './i18n/locale'
import { MeasureBar } from './MeasureBar'
import { PageLink } from './PageLink'
import { useOnPaper } from './paper'
import { PartBox } from './PartBox'
import { requesterLabel } from './people'
import { assetHref, go, requesterHref } from './route'
import { ShareCell } from './ShareCell'
import type { FilteredOn } from './statisticsTabs'
import { ticketsShare } from './statisticsWords'
import { Tag } from './Tag'
import { useFirstRows } from './useFirstRows'

export function StatisticsCustomersTab({ answer, query, filteredOn }: {
  answer: StatisticsCustomers
  query: StatisticsQuery
  filteredOn: FilteredOn
}) {
  const i18n = useI18n()
  const { t } = i18n
  const told = useTold('customers')
  const leftOut = answer.solutions_left_out ? solutionsLeftOutWords(answer.solutions_left_out, i18n) : []
  return (
    <>
      <div className="count-boxes">
        {told('customers_with_ticket') && <FigureBox label={t('statistics.customers.withTicket')} figure={answer.customers_with_ticket} />}
        <OpenedBox label={t('statistics.customers.withAsset')} figure={answer.tickets_with_asset} />
        <OpenedBox label={t('statistics.customers.fromPortal')} figure={answer.tickets_from_portal} />
        <OpenedBox label={t('statistics.customers.fromAddons')} figure={answer.tickets_from_addons} />
      </div>
      <p className="muted">{t('statistics.customers.line')}</p>
      {told('by_customer') && (
        <>
          {leftOut.length > 0 && <p className="notice">{leftOut.join(' ')}</p>}
          <Customers answer={answer} filtered={query.customer} filteredOn={filteredOn} />
        </>
      )}
      <div className="share-cards">
        <Topics rows={answer.by_topic} />
        {told('requesters') && <Requesters answer={answer.requesters} />}
      </div>
      <Assets answer={answer.assets} />
    </>
  )
}

/** A part of the tickets opened in the period: the share, how many of how many, and its change. */
function OpenedBox({ label, figure }: { label: string; figure: StatisticsPartOfOpenedFigure }) {
  const { t, formatNumber } = useI18n()
  return (
    <PartBox label={label} part={ticketsShare(figure)} before={ticketsShare(figure.before)}
      noneBefore="statistics.customers.noneOpenedBefore"
      how={figure.of === 0 ? t('statistics.noneOpened')
        : t('statistics.customers.ofOpened', { tickets: formatNumber(figure.tickets), of: formatNumber(figure.of) })} />
  )
}

/**
 * The customers there is something to tell of. Each row, by the link of its name, leads to the page filtered
 * on that customer, or back to every customer from the one the page is `filtered` on, so that the link
 * chosen keeps the keyboard's focus.
 */
function Customers({ answer, filtered, filteredOn }: {
  answer: StatisticsCustomers
  filtered: string | undefined
  filteredOn: FilteredOn
}) {
  const i18n = useI18n()
  const { t, formatNumber } = i18n
  const choice = useId()
  const onPaper = useOnPaper()
  const { by_customer: customers, hours } = answer
  const { shown, more } = useFirstRows(customers, 'statistics.sla.allCustomers')
  const title = t('statistics.customers.byCustomer')
  if (customers.length === 0) {
    return (
      <Card title={title}>
        <p className="empty">{t('statistics.customers.noCustomer')}{!answer.times_told && <>{' '}{t('statistics.notPerAgent')}</>}</p>
      </Card>
    )
  }
  const href = (id: string) => filteredOn({ customer: id === filtered ? '' : id })
  const most = Math.max(...customers.map(({ opened }) => opened))
  return (
    <Card title={title}
      line={(
        <>
          {!onPaper && <><span id={choice}>{t(filtered ? 'statistics.customers.rowChosen' : 'statistics.customers.chooseRow')}</span>{' '}</>}
          {t('statistics.customers.byCustomerLine')}{' '}
          {t(answer.times_told ? 'statistics.customers.byCustomerDeadlines' : 'statistics.notPerAgent')}
        </>
      )}>
      <div className="table-scroll">
        <table className="share-table opening">
          <thead>
            <tr>
              <th scope="col">{t('filters.customer')}</th>
              <th scope="col">{t('statistics.overTime.opened')}</th>
              <th scope="col" className="figure">{t('statistics.overTime.resolved')}</th>
              <th scope="col" className="figure">{t('statistics.openNow')}</th>
              {answer.times_told && (
                <>
                  <th scope="col" className="figure">{t('statistics.times.solutionMedian')}</th>
                  <th scope="col">{t('statistics.sla.metInPeriod')}</th>
                </>
              )}
            </tr>
          </thead>
          <tbody>
            {shown.map(({ id, name, offboarded, opened, resolved, open_now: open, solution, deadlines, to_respect_percent: toRespect }) => (
              // The name is the link; the rest of the row is a larger target for the mouse.
              <tr key={id} onClick={() => go(href(id))}>
                <th scope="row">
                  <PageLink href={href(id)} aria-current={id === filtered || undefined} aria-describedby={choice}>{name}</PageLink>
                  {offboarded && <> <Tag tone="ended">{t('marker.offboarded')}</Tag></>}
                </th>
                <CountCell count={opened} most={most} />
                <td className="figure">{formatNumber(resolved)}</td>
                <td className="figure">{formatNumber(open)}</td>
                {solution && (
                  <td className="figure">
                    {durationWords(solution.median_seconds, solution.day_seconds, i18n, hours?.day_seconds)}
                    {solution.tickets > 0 && <span className="chart-note">{t('statistics.times.ofTickets', { count: solution.tickets })}</span>}
                  </td>
                )}
                {deadlines && <ShareCell share={deadlines} toRespect={toRespect} />}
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
  const { shown, more } = useFirstRows(rows, 'statistics.times.allTopics', { chart: true })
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
  const { shown, more } = useFirstRows(requesters, 'statistics.customers.allRequesters', { of })
  return (
    <MostTickets title={t('statistics.customers.requesters')} line={t('statistics.customers.openedLine')}
      none={t('statistics.customers.noRequester')} headings={[t('statistics.customers.requester'), t('filters.customer')]}
      most={requesters[0]?.tickets ?? 0} listed={requesters.length} of={of} more={more}
      rows={shown.map(({ id, name, address, departed, customer_name: customer, tickets }) => ({
        id, tickets, href: requesterHref(id), cells: [customer],
        name: <><PageLink href={requesterHref(id)}>{requesterLabel(t, name, address)}</PageLink>{departed && <DepartedMarker />}</>,
      }))} />
  )
}

function Assets({ answer: { of, assets } }: { answer: StatisticsCustomers['assets'] }) {
  const { t } = useI18n()
  const forCustomer = useCustomerReport() !== null
  const { shown, more } = useFirstRows(assets, 'statistics.customers.allAssets', { of })
  return (
    <MostTickets title={t('statistics.customers.assets')} line={t('statistics.customers.assetsLine')}
      none={t('statistics.customers.noAsset')}
      headings={[t('statistics.customers.asset'), t('statistics.customers.kind'), ...(forCustomer ? [] : [t('filters.customer')])]}
      most={assets[0]?.tickets ?? 0} listed={assets.length} of={of} more={more}
      rows={shown.map(({ id, name, kind, retired, customer_name: customer, tickets }) => ({
        id, tickets, href: assetHref(id), cells: forCustomer ? [kind] : [kind, customer],
        name: <><PageLink href={assetHref(id)}>{name}</PageLink>{retired && <> <Tag tone="ended">{t('marker.retired')}</Tag></>}</>,
      }))} />
  )
}

/**
 * Who or what had the most tickets, a row each, with the count last, in a column of its own. `headings`:
 * those of the other columns. The name in a row is the link to its `href`. `most`: the count of the first. `listed`: how many the core listed, of the
 * `of` there are.
 */
function MostTickets({ title, line, none, headings, rows, most, listed, of, more }: {
  title: string
  line: string
  none: string
  headings: string[]
  rows: { id: string; href: string; name: ReactNode; cells: string[]; tickets: number }[]
  most: number
  listed: number
  of: number
  more: ReactNode
}) {
  const { t, formatNumber } = useI18n()
  const onPaper = useOnPaper()
  if (listed === 0) return <Card title={title}><p className="empty">{none}</p></Card>
  return (
    <Card title={title} line={line}>
      <div className="table-scroll">
        <table className="share-table most-tickets opening">
          <thead>
            <tr>
              {headings.map((heading) => <th key={heading} scope="col">{heading}</th>)}
              <th scope="col">{t('statistics.times.tickets')}</th>
            </tr>
          </thead>
          <tbody>
            {rows.map(({ id, href, name, cells, tickets }) => (
              <tr key={id} onClick={() => go(href)}>
                <th scope="row">{name}</th>
                {cells.map((cell, i) => <td key={headings[i + 1]}>{cell}</td>)}
                <CountCell count={tickets} most={most} />
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      {more}
      {!onPaper && of > listed && (
        <p className="hint">{t('statistics.customers.cut', { listed: formatNumber(listed), of: formatNumber(of) })}</p>
      )}
    </Card>
  )
}
