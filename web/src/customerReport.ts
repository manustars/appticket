// The report for a customer: the statistics of the page filtered on it, on paper and as a file, to be sent as
// they are. They have only what is of that customer, and no agent's name. The pieces of the page, which
// draw the paper too (paper.ts), ask here whether they are in one, and leave out what stays in the help desk.
import { createContext, useContext } from 'react'
import type {
  CustomerDetail, Sla, SlaContent, StatisticsCustomers, StatisticsHours, StatisticsOverview, StatisticsSla, StatisticsTimes,
} from './api/client'
import { clockWords, slaHoursWords } from './durationWords'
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

/** The figures of a tab's answer, beside what the read of every tab says. */
type Figure<Answer> = Exclude<keyof Answer, 'period' | 'period_before' | 'complete_from' | 'figures_per_agent' | 'times_told'>

/** The answers of the tabs a report has. */
interface Answers {
  overview: StatisticsOverview
  sla: StatisticsSla
  times: StatisticsTimes
  customers: StatisticsCustomers
}

/**
 * Whether a report has each figure, or it is the help desk's own (docs/domain-rules.md, "Statistics"). All of
 * them are here, so that one the core adds does not compile until it is said which of the two it is.
 */
export const inReport: { [Tab in keyof Answers]: Record<Figure<Answers[Tab]>, boolean> } = {
  overview: {
    opened: true, resolved: true, first_response: true, solution: true, hours: true, open_now: true, over_time: true,
    open_by_age: true, arrivals: true, by_origin: true, by_priority: true,
    // The help desk's own warning, before any deadline is missed.
    at_risk_now: false,
  },
  sla: {
    first_response: true, solution: true, met: true, missed: true, to_respect_percent: true, over_time: true,
    by_priority: true, missed_deadlines: true, priority_changed: true, reopened: true,
    // Its name and its times: the customer's own SLA is told instead.
    default_sla: false,
    inbox_sorted: false,
    // The open tickets by their nearest deadline: the portal shows none still to come either.
    now: false,
    by_customer: false,
  },
  times: {
    first_response: true, solution: true, hours: true, first_response_bands: true, solution_bands: true, by_priority: true,
    by_topic: true, time_spent: true, single_reply: true,
  },
  customers: {
    tickets_with_asset: true, tickets_from_portal: true, tickets_from_addons: true, by_topic: true, assets: true,
    // One customer is compared with none; what is left out, and the hours, are of the times in that table.
    customers_with_ticket: false, by_customer: false, solutions_left_out: false, hours: false,
    // A list of people by their tickets.
    requesters: false,
  },
}

/** Whether `figure` of the answer of `tab` is told where `report` is made; all of them are on the page. */
export const isTold = <Tab extends keyof Answers>(report: CustomerReport | null, tab: Tab, figure: Figure<Answers[Tab]>): boolean =>
  report === null || inReport[tab][figure]

/** What of the answer of `tab` is told where it is drawn: on the page, or in a report. */
export function useTold<Tab extends keyof Answers>(tab: Tab): (figure: Figure<Answers[Tab]>) => boolean {
  const report = useCustomerReport()
  return (figure) => isTold(report, tab, figure)
}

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
 * Which hours the times of a report count, and what a day is worth in them: the longest of the default SLA,
 * whichever the customer's is. The hours of the default one are told only to a customer without an SLA,
 * whose tickets count in them, and its name never.
 */
export function reportHoursWords(
  { counted, default_sla: usual, day_seconds: day }: StatisticsHours, sla: SlaContent | null, words: Pick<I18n, 't' | 'locale' | 'formatNumber'>,
): string {
  if (counted === 'clock' || !usual) return clockWords(day, words)
  const hours = sla ? null : words.t('statistics.report.hoursDefault', {
    hours: coverageWords(usual.content, words), closed: closedDaysWords(usual.content, words),
  })
  return slaHoursWords(hours, day, words)
}
