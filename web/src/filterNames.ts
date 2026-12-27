// The names of what the statistics are filtered on: the address has ids alone, and the lists the filters are
// chosen from have the names. On the screen a name may come after the figures; on paper it is there or
// nothing is printed (usePrintedTabs.ts).
import type { CustomerSummary, StatisticsAgent, Topic } from './api/client'
import { whileWanted } from './everyTab'
import { inLocale, type Locale } from './i18n/locale'
import type { StatisticsFilters } from './route'
import type { FilterNames } from './statisticsWords'
import { flatten } from './topicTree'

/** The lists the names are found in, each null while it is not known. */
export interface FilterLists {
  customers: CustomerSummary[] | null
  topics: Topic[] | null
  agents: StatisticsAgent[] | null
}

/** The names of `filters`, `unknown` for one its list does not have. */
export function filterNames(
  { customer, topic, agent }: Pick<StatisticsFilters, 'customer' | 'topic' | 'agent'>, { customers, topics, agents }: FilterLists,
  locale: Locale, unknown: string,
): FilterNames {
  const found = topics && flatten(topics).find(({ topic: { id } }) => id === topic)
  return {
    customer: customers && (customers.find(({ id }) => id === customer)?.name ?? unknown),
    topic: topics && (found ? inLocale(found.topic.path, locale) : unknown),
    agent: agents && (agents.find(({ id }) => id === agent)?.name ?? unknown),
  }
}

/** Whether the words of `filters` can be said whole. */
export const namesKnown = (filters: StatisticsFilters, names: FilterNames) =>
  (['customer', 'topic', 'agent'] as const).every((filter) => !filters[filter] || names[filter] !== null)

/**
 * The lists that name the filters in force, read again: those of the page can be older than the figures, and
 * lack an agent who has them since. Read before the figures: whoever may no longer see that agent's is then
 * refused the figures, and not told that there is no such agent. `wanted`: whether the page still asks for them.
 */
export async function readFilterLists(filters: StatisticsFilters, read: {
  customers: () => Promise<CustomerSummary[]>
  topics: () => Promise<Topic[]>
  agents: () => Promise<StatisticsAgent[]>
}, wanted: () => boolean): Promise<FilterLists> {
  return {
    customers: filters.customer ? await whileWanted(wanted, read.customers) : null,
    topics: filters.topic ? await whileWanted(wanted, read.topics) : null,
    agents: filters.agent ? await whileWanted(wanted, read.agents) : null,
  }
}

/**
 * Whether the figures filtered on an agent came after a list with no agent at all. While figures per agent are
 * on it has at least the agent who asks: they were turned on in between, and the list lacks the name.
 */
export const agentsTurnedOnSince = ({ agents }: FilterLists) => agents?.length === 0
