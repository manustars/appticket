// The report for a customer: the statistics of the page filtered on it, on paper and as a file, to be sent as
// they are. They have only what is of that customer, and no agent's name. The pieces of the page, which
// draw the paper too (paper.ts), ask here whether they are in one, and leave out what stays in the help desk.
import { createContext, useContext } from 'react'
import type { CustomerDetail, Sla, SlaContent, StatisticsHours } from './api/client'
import { hoursWords } from './durationWords'
import type { I18n } from './i18n/translate'
import { onlyOfTickets, type StatisticsFilters } from './route'
import { closedDaysWords, coverageWords } from './slaWords'
import type { StatisticsTab } from './statisticsTabs'
import { filterWords, type FilterNames } from './statisticsWords'

export interface CustomerReport {
  /** The customer's name. */
  customer: string
  /** What its SLA says now; null while it has none. */
  sla: SlaContent | null
}

export const ForCustomer = createContext<CustomerReport | null>(null)

/** The report that what is drawn is for; null on the page, and on the paper of the page. */
export const useCustomerReport = () => useContext(ForCustomer)

/** What the SLA of `customer` says now, among `slas`: a retired one too, which the customer keeps. */
export function slaOf({ sla }: Pick<CustomerDetail, 'sla'>, slas: Sla[]): SlaContent | null {
  return slas.find(({ id }) => id === sla.id)?.version.content ?? null
}

/** The tabs a report has, under their names there: how the help desk works as a team is not of a customer. */
export const reportTabs = (tabs: readonly StatisticsTab[]): StatisticsTab[] =>
  tabs.filter(({ id }) => id !== 'team')
    .map((tab) => (tab.id === 'customers' ? { ...tab, label: 'statistics.report.topicsAndAssets' } : tab))

/** The period of a report, and the filters that make it only a part of the customer's tickets. */
export function reportScope(period: string, filters: StatisticsFilters, names: FilterNames, i18n: Pick<I18n, 't'>): string {
  // The customer is in the title.
  const others = { ...filters, customer: '' }
  return onlyOfTickets(others) ? i18n.t('statistics.scope', { period, filters: filterWords(others, names, i18n) }) : period
}

/**
 * Which hours the times of a report count, and what a day is worth in them. The SLA they would go by
 * without one is another agreement's: its hours are told only where the customer has none, and its name never.
 */
export function reportHoursWords(
  { counted, default_sla: usual, day_seconds: day }: StatisticsHours, sla: SlaContent | null, words: Pick<I18n, 't' | 'locale' | 'formatNumber'>,
): string {
  const { t } = words
  const worth = day ? hoursWords(day, words) : null
  if (counted === 'clock' || !usual) return t('statistics.report.hoursClock', { day: worth ?? '–' })
  return [
    t('statistics.report.hoursSla'),
    !sla && t('statistics.report.hoursUsual', {
      hours: coverageWords(usual.content, words), closed: closedDaysWords(usual.content, words),
    }),
    worth ? t('statistics.report.hoursDay', { day: worth }) : t('statistics.report.hoursNoDay'),
  ].filter(Boolean).join(' ')
}
