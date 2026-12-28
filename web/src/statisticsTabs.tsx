// The tabs of the statistics, one entry each: its address, its name, the read of the core that
// answers it and how the answer is drawn. A new tab is one entry here; the page (Statistics.tsx)
// owns what all of them share: the period, the filters and the hours, the words that say them, the
// wait for the answer, the day from which the figures are complete and whether figures per agent are on.
import type { ReactNode } from 'react'
import {
  statisticsCustomers, statisticsOverview, statisticsSla, statisticsTeam, statisticsTimes, type StatisticsHours, type StatisticsOverview,
  type StatisticsQuery,
} from './api/client'
import type { PlainKey } from './i18n/catalog'
import type { StatisticsFilters } from './route'
import { StatisticsCustomersTab } from './StatisticsCustomersTab'
import { StatisticsOverviewTab } from './StatisticsOverviewTab'
import { StatisticsSlaTab } from './StatisticsSlaTab'
import { StatisticsTeamTab } from './StatisticsTeamTab'
import { StatisticsTimesTab } from './StatisticsTimesTab'

/** What the read of every tab says beside its figures. */
interface Common extends Pick<StatisticsOverview, 'period' | 'complete_from' | 'figures_per_agent' | 'times_told'> {
  /** The hours its times are counted in, of a tab that tells how long tickets take, where they are told. */
  hours?: StatisticsHours | null
}

/** The address of the page filtered on a customer or an agent, or on none for '', with all else as it is chosen now. */
export type FilteredOn = (row: Partial<Pick<StatisticsFilters, 'customer' | 'agent'>>) => string

interface Entry<Answer extends Common> {
  /** Its word in the address, `#/statistics/<id>`: links to it are written down, so it does not change. */
  id: string
  label: PlainKey
  read: (query: StatisticsQuery) => Promise<Answer>
  /**
   * With what it was asked, for a tab that says what the filters leave out, and the addresses of the
   * page on another customer or agent, for one whose rows filter it.
   */
  draw: (answer: Answer, query: StatisticsQuery, filteredOn: FilteredOn) => ReactNode
  lacks: (answer: Answer) => boolean
  /** Of a tab that has no times and no deadlines, whatever the filters. */
  volumesAlone?: true
}

/** What a tab was answered, with its figures ready to be drawn. */
export interface TabAnswer {
  period: Common['period']
  completeFrom: string | null
  figuresPerAgent: Common['figures_per_agent']
  /** Whether there are times or deadlines among its figures: there are none while it is filtered on an agent. */
  tellsTimes: boolean
  /** Null without times, when it goes by no choice of hours. */
  hours: StatisticsHours | null
  figures: (filteredOn: FilteredOn) => ReactNode
  /** Whether to say what brings more to count. */
  lacks: boolean
}

export interface StatisticsTab {
  id: string
  label: PlainKey
  load: (query: StatisticsQuery) => Promise<TabAnswer>
}

/** A tab whose answer is of its own type, which only its `read` and its `draw` know. */
const tab = <Answer extends Common>({ id, label, read, draw, lacks, volumesAlone }: Entry<Answer>): StatisticsTab => ({
  id,
  label,
  load: async (query) => {
    const answer = await read(query)
    return {
      period: answer.period,
      completeFrom: answer.complete_from ?? null,
      figuresPerAgent: answer.figures_per_agent,
      tellsTimes: answer.times_told && !volumesAlone,
      hours: answer.hours ?? null,
      figures: (filteredOn) => draw(answer, query, filteredOn),
      lacks: lacks(answer),
    }
  },
})

type Counted = { value: number }
type OfThem = { of: number }
type Timed = { tickets: number }

/** Whether each tab has a card with nothing to count that a longer period or fewer filters could bring. */
export const lacks = {
  overview: ({ opened }: { opened: Counted }) => opened.value === 0,
  // Without an SLA no period has a deadline.
  sla: ({ default_sla: sla, first_response: first, solution }: { default_sla?: unknown; first_response?: OfThem | null; solution?: OfThem | null }) =>
    Boolean(sla) && first?.of === 0 && solution?.of === 0,
  times: ({ first_response: first, solution, single_reply: single }: { first_response?: Timed | null; solution?: Timed | null; single_reply: OfThem }) =>
    (first && solution ? first.tickets === 0 || solution.tickets === 0 : single.of === 0),
  customers: ({ customers_with_ticket: customers }: { customers_with_ticket: Counted }) => customers.value === 0,
  team: ({ proposals, remote_sessions: sessions }: { proposals: OfThem; remote_sessions: Counted }) => proposals.of === 0 || sessions.value === 0,
}

/** The tabs, in the order they are shown. */
export const statisticsTabs: readonly StatisticsTab[] = [
  tab({
    id: 'overview',
    label: 'statistics.overview',
    read: statisticsOverview,
    draw: (answer) => <StatisticsOverviewTab answer={answer} />,
    lacks: lacks.overview,
  }),
  tab({
    id: 'sla',
    label: 'statistics.sla',
    read: statisticsSla,
    draw: (answer, query) => <StatisticsSlaTab answer={answer} query={query} />,
    lacks: lacks.sla,
  }),
  tab({
    id: 'times',
    label: 'statistics.times',
    read: statisticsTimes,
    draw: (answer) => <StatisticsTimesTab answer={answer} />,
    lacks: lacks.times,
  }),
  tab({
    id: 'customers',
    label: 'statistics.customers',
    read: statisticsCustomers,
    draw: (answer, query, filteredOn) => <StatisticsCustomersTab answer={answer} query={query} filteredOn={filteredOn} />,
    lacks: lacks.customers,
  }),
  tab({
    id: 'team',
    label: 'statistics.team',
    read: statisticsTeam,
    draw: (answer, query, filteredOn) => <StatisticsTeamTab answer={answer} query={query} filteredOn={filteredOn} />,
    lacks: lacks.team,
    volumesAlone: true,
  }),
]

/**
 * Whether figures already read may stay on the page while those for `filters` are read: not times and
 * deadlines once an agent is chosen, whose they would seem.
 */
export const mayStay = ({ tellsTimes }: Pick<TabAnswer, 'tellsTimes'>, { agent }: Pick<StatisticsFilters, 'agent'>): boolean =>
  !(tellsTimes && agent)

/** The tab the page shows for the word its address names: the first when it names none there is. */
export const shownStatisticsTab = (named: string | null): StatisticsTab =>
  statisticsTabs.find(({ id }) => id === named) ?? statisticsTabs[0]
