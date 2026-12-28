// What the queue's filters are picked among, and the words for those in force: read once for the
// filter bar (Tickets.tsx) and the pills above the queue's groups (Bench.tsx).
import { useCallback } from 'react'
import {
  getAsset,
  getCustomer,
  listAgents,
  listAllCustomers,
  listTopics,
  isNotFound,
  type CustomerDetail,
  type CustomerSummary,
  type OwnRefresh,
  type Topic,
} from './api/client'
import { useI18n } from './i18n/context'
import { inLocale } from './i18n/locale'
import { isOnSwitch, type FilterName } from './queue'
import { allStates, type TicketFilters } from './route'
import { useLoad } from './useAction'
import { usePoll } from './usePoll'

export interface FilterChoices {
  /** Null while they are loading, as the topics and the sites. */
  customers: CustomerSummary[] | null
  topics: Topic[] | null
  /** The chosen customer's, retired ones too. */
  sites: CustomerDetail['sites'] | null
  /**
   * What the filter `name` narrows to, in words: `…` while its name is not known yet, and the same
   * words for an id nothing has and for one outside the agent's customer access; the id itself
   * where the lists read cannot tell whether something has it.
   */
  valueOf: (name: FilterName) => string
}

/**
 * The words for the one of `loaded` that has `id`; `notFound` when none has it, or the core says so;
 * `…` while that is not known, also after a failure that says nothing of it, as of a core that is
 * not reached.
 */
export function nameOf<T extends { id: string }>(
  loaded: { data: T[] | null; error: unknown }, id: string, words: (one: T) => string, notFound: string,
): string {
  const one = loaded.data?.find((one) => one.id === id)
  if (one) return words(one)
  return loaded.data || isNotFound(loaded.error) ? notFound : '…'
}

export function useFilterChoices(filters: TicketFilters, onSignedOut: () => void): FilterChoices {
  const { t, locale } = useI18n()
  // Agents are named only for an agent's id in the address; the switch needs none.
  const byAgent = !isOnSwitch(filters.assignee)
  const loadAgents = useCallback(
    (ownRefresh: OwnRefresh) => (byAgent ? listAgents(ownRefresh) : Promise.resolve([])), [byAgent])
  const agents = useLoad(loadAgents, onSignedOut)
  const customers = useLoad(listAllCustomers, onSignedOut)
  // A site is picked among the chosen customer's: site names are only unique within a customer.
  const loadSites = useCallback(
    (ownRefresh: OwnRefresh) => (filters.customer ? getCustomer(filters.customer, ownRefresh).then((c) => c.sites) : Promise.resolve([])),
    [filters.customer])
  const sites = useLoad(loadSites, onSignedOut)
  // An asset is named only for an asset's id in the address, which its page and the asset list
  // link to: the bar has no list of assets to pick from.
  const loadAsset = useCallback(
    (ownRefresh: OwnRefresh) => (filters.asset ? getAsset(filters.asset, ownRefresh).then((a) => [a]) : Promise.resolve([])),
    [filters.asset])
  const assets = useLoad(loadAsset, onSignedOut)
  const topics = useLoad(listTopics, onSignedOut)

  // What could not be read is asked again with the bench's own refreshes, until it answers.
  usePoll((ownRefresh) => {
    for (const { error, reload } of [agents, customers, sites, assets, topics]) {
      if (error !== null && !isNotFound(error)) void reload(ownRefresh)
    }
  })

  const notFound = t('filters.notFound')
  const valueOf = (name: FilterName): string => {
    switch (name) {
      case 'states':
        return filters.states.length === allStates.length ? t('filters.allStates') : filters.states.map((s) => t(`state.${s}`)).join(', ')
      case 'atRisk':
        return t('filters.deadline.atRisk')
      case 'assignee':
        // Only the active agents are listed: another's id may be of one deactivated since.
        return nameOf(agents, filters.assignee, (a) => a.name, filters.assignee)
      case 'customer':
        return nameOf(customers, filters.customer, (c) => c.name, notFound)
      case 'site':
        // Without its customer, as an address can ask for it, nothing says which site it is.
        return filters.customer ? nameOf(sites, filters.site, (s) => s.name, notFound) : filters.site
      case 'asset':
        return nameOf(assets, filters.asset, (a) => a.name, notFound)
      case 'topic':
        return nameOf(topics, filters.topic, (x) => inLocale(x.path, locale), notFound)
      case 'q':
        return filters.q
    }
  }
  return { customers: customers.data, topics: topics.data, sites: sites.data, valueOf }
}
