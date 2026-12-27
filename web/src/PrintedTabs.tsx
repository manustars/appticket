// The paper of the statistics page: the tabs printed with the words of their head, or why there are none.
import { ForCustomer, reportScope, type CustomerReport } from './customerReport'
import type { PaperSection } from './everyTab'
import { filterNames, namesKnown, type FilterLists } from './filterNames'
import { useI18n } from './i18n/context'
import type { StatisticsFilters } from './route'
import { StatisticsPaper } from './StatisticsPaper'
import { filterWords, periodWords } from './statisticsWords'

/** The figures of some tabs, all for the same filters, with the lists that name them. */
export interface Printed {
  sections: PaperSection[]
  filters: StatisticsFilters
  lists: FilterLists
  /** When their reading began: each tab has a read of its own. */
  readFrom: number
  /** For the report for the customer they are filtered on. */
  report?: CustomerReport
}

/** What is printed, with what its head says; or that the page had no figures, or not yet the names of their filters. */
export function PrintedTabs({ printed }: { printed: Printed | null }) {
  const i18n = useI18n()
  const { t, locale } = i18n
  const title = t('statistics.title')
  if (printed?.report) return <PrintedReport printed={printed} report={printed.report} />
  const names = printed && filterNames(printed.filters, printed.lists, locale, t('filters.notFound'))
  if (!printed || !names || !namesKnown(printed.filters, names)) {
    return (
      <StatisticsPaper title={title} fileTitle={title} ofAgent={false} sections={[]}
        note={t(printed ? 'statistics.paper.noNames' : 'statistics.paper.none')} />
    )
  }
  const { sections, filters, readFrom } = printed
  const period = periodWords(sections[0].answer.period, locale)
  return (
    <StatisticsPaper title={title} fileTitle={`${title}, ${period}`} readFrom={readFrom} ofAgent={Boolean(filters.agent)} sections={sections}
      scope={t('statistics.scope', { period, filters: filterWords(filters, names, i18n) })}
      note={sections.length === 1 ? t('statistics.paper.oneTab', { tab: t(sections[0].tab.label) }) : undefined} />
  )
}

/** The report for a customer: its name in the title and in that of the file, and of the filters only the others. */
function PrintedReport({ printed: { sections, filters, lists, readFrom }, report }: { printed: Printed; report: CustomerReport }) {
  const i18n = useI18n()
  const { t, locale } = i18n
  const title = t('statistics.report.title', { name: report.customer })
  const period = periodWords(sections[0].answer.period, locale)
  const names = filterNames(filters, lists, locale, t('filters.notFound'))
  return (
    <ForCustomer value={report}>
      <StatisticsPaper title={title} fileTitle={`${title}, ${period}`} readFrom={readFrom} ofAgent={false} sections={sections}
        scope={reportScope(period, filters, names, i18n)} />
    </ForCustomer>
  )
}
