// The paper of the statistics page: the tabs printed with the words of their head, or why there are none.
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
}

/** What is printed, with what its head says; or that the page had no figures, or not yet the names of their filters. */
export function PrintedTabs({ printed }: { printed: Printed | null }) {
  const i18n = useI18n()
  const { t, locale } = i18n
  const title = t('statistics.title')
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
