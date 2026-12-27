// The options of the selects that narrow a page to a customer, a topic or an agent, those with only a past
// apart from the others: an offboarded customer keeps its tickets and assets, a retired topic its tickets and
// a deactivated agent the closed ones, so they can be picked too. What the address asks for and the list does
// not have, as a customer outside the agent's customer access, has an option of its own, called `unknown`.
import type { CustomerSummary, StatisticsAgent, Topic } from './api/client'
import { useI18n } from './i18n/context'
import { inLocale } from './i18n/locale'
import { flatten, sortedByName } from './topicTree'

interface Props<T> {
  /** Null while they are loading. */
  list: T[] | null
  /** The id chosen, '' for none. */
  chosen: string
  unknown: string
}

export function CustomerOptions({ list, chosen, unknown }: Props<CustomerSummary>) {
  const { t } = useI18n()
  const active = list?.filter((c) => !c.offboarded_at) ?? []
  const offboarded = list?.filter((c) => c.offboarded_at) ?? []
  return (
    <>
      {active.map((c) => (
        <option key={c.id} value={c.id}>{c.is_help_desk ? t('customer.helpDesk', { name: c.name }) : c.name}</option>
      ))}
      {offboarded.length > 0 && (
        <optgroup label={t('filters.offboarded')}>
          {offboarded.map((c) => <option key={c.id} value={c.id}>{c.name}</option>)}
        </optgroup>
      )}
      {chosen && list && !list.some((c) => c.id === chosen) && <option value={chosen}>{unknown}</option>}
    </>
  )
}

/** Each topic by its whole path; picking one gives its tickets and those of the topics under it. */
export function TopicOptions({ list, chosen, unknown }: Props<Topic>) {
  const { t, locale } = useI18n()
  const topics = list ? flatten(sortedByName(list, locale)).map(({ topic }) => topic) : []
  const active = topics.filter((x) => !x.retired_at)
  const retired = topics.filter((x) => x.retired_at)
  return (
    <>
      {active.map((x) => <option key={x.id} value={x.id}>{inLocale(x.path, locale)}</option>)}
      {retired.length > 0 && (
        <optgroup label={t('filters.retiredTopics')}>
          {retired.map((x) => <option key={x.id} value={x.id}>{inLocale(x.path, locale)}</option>)}
        </optgroup>
      )}
      {chosen && list && !topics.some((x) => x.id === chosen) && <option value={chosen}>{unknown}</option>}
    </>
  )
}

/** The agents the core lets the page be filtered on, which for some is only themself. */
export function AgentOptions({ list, chosen, unknown }: Props<StatisticsAgent>) {
  const { t } = useI18n()
  const active = list?.filter((a) => !a.deactivated) ?? []
  const deactivated = list?.filter((a) => a.deactivated) ?? []
  return (
    <>
      {active.map((a) => <option key={a.id} value={a.id}>{a.name}</option>)}
      {deactivated.length > 0 && (
        <optgroup label={t('filters.deactivatedAgents')}>
          {deactivated.map((a) => <option key={a.id} value={a.id}>{a.name}</option>)}
        </optgroup>
      )}
      {chosen && list && !list.some((a) => a.id === chosen) && <option value={chosen}>{unknown}</option>}
    </>
  )
}
