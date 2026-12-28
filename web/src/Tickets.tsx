import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react'
import type { TicketState, TicketSummary } from './api/client'
import { CustomerOptions, TopicOptions } from './FilterOptions'
import { useI18n } from './i18n/context'
import { ShortInstant } from './Instant'
import { Pill, Pills } from './Pills'
import { PriorityTag } from './PriorityTag'
import { TicketStateMark } from './StateMark'
import { TopicPath } from './TopicPicker'
import {
  allStates,
  go,
  notClosed,
  ticketHref,
  type TicketFilters,
} from './route'
import { filtersInForce, isOnSwitch, withoutBarFilters } from './queue'
import type { FilterChoices } from './useFilterChoices'

/** How long typing pauses before the search is sent. */
const searchDelay = 300

/**
 * Tickets as rows, each a link to its ticket; resolved and closed ones dimmed (index.css): the
 * tickets of one requester, on the requester's page, so no row names who asked. The topic is
 * told by its path in the agent's language, marked when retired. Every column wraps, so that the
 * table fits a narrower window before it scrolls. When each was updated reads in short, its exact
 * time when pressed.
 */
export function TicketTable({ tickets }: { tickets: TicketSummary[] }) {
  const { t } = useI18n()
  return (
    <table className="tickets opening">
      <thead>
        <tr>
          <th>{t('tickets.number')}</th><th>{t('tickets.title')}</th><th>{t('tickets.topic')}</th>
          <th>{t('tickets.customer')}</th>
          <th>{t('tickets.sites')}</th><th>{t('tickets.assignee')}</th><th>{t('tickets.state')}</th>
          <th>{t('tickets.priority')}</th>
          <th>{t('tickets.updated')}</th>
        </tr>
      </thead>
      <tbody>
        {tickets.map((ticket) => (
          // The title is the link; the rest of the row is a larger target for the mouse.
          <tr key={ticket.id} className={ticket.state} onClick={() => go(ticketHref(ticket.number))}>
            <td className="number">{ticket.number}</td>
            <td className="title"><a href={ticketHref(ticket.number)}>{ticket.title}</a></td>
            <td>{ticket.topic ? <TopicPath topic={ticket.topic} /> : '—'}</td>
            <td>{ticket.customer_name}</td>
            <td>{ticket.sites.length > 0 ? ticket.sites.map((s) => s.name).join(', ') : '—'}</td>
            <td>{ticket.assignee_name ?? '—'}</td>
            <td><TicketStateMark state={ticket.state} /></td>
            <td><PriorityTag priority={ticket.priority} done={ticket.state === 'resolved' || ticket.state === 'closed'} /></td>
            <td className="when"><ShortInstant at={ticket.updated_at} /></td>
          </tr>
        ))}
      </tbody>
    </table>
  )
}

/** The pill pressed for the states asked for; 'other' for any set an address names by hand. */
function stateChoice(states: TicketState[]): 'all' | 'notClosed' | 'other' {
  if (states.length === allStates.length) return 'all'
  if (states.length === notClosed.length && notClosed.every((s) => states.includes(s))) return 'notClosed'
  return 'other'
}

/**
 * The filters of the queue but whose tickets it shows, which the bench's switch picks: the state,
 * the customer and its site, the topic, the asset an address asks for and the words to search.
 * `onChange` is told the filters to show next; `onReset` that none is left in force, and the button
 * that did it is gone.
 */
export function TicketFilterBar({ filters, choices, onChange, onReset }: {
  filters: TicketFilters
  choices: FilterChoices
  onChange: (filters: TicketFilters) => void
  onReset: () => void
}) {
  const { t } = useI18n()
  // The filters and what to tell of them as they are when a change is made, which for the search
  // is a moment after its last key.
  const latest = useRef({ filters, onChange })
  useLayoutEffect(() => {
    latest.current = { filters, onChange }
  })
  const setFilters = useCallback((change: Partial<TicketFilters>) => {
    latest.current.onChange({ ...latest.current.filters, ...change })
  }, [])
  const { customers, topics, sites, valueOf } = choices
  const choice = stateChoice(filters.states)
  const reset = withoutBarFilters(filters)
  const isDefault = filtersInForce(filters).length === 0

  // The search box keeps what is typed; the address follows once typing pauses.
  const [text, setText] = useState(filters.q)
  const [shownQ, setShownQ] = useState(filters.q)
  if (filters.q !== shownQ) {
    // The address changed from elsewhere (reset, back button): show what it asks for.
    setShownQ(filters.q)
    if (filters.q !== text.trim()) setText(filters.q)
  }
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined)
  useEffect(() => () => clearTimeout(timer.current), [])
  // Words changed from elsewhere, as by the cross of their pill, are not undone by those typed just
  // before: a search still to be sent goes. One this box sent leaves what was typed since.
  const sent = useRef(filters.q)
  useEffect(() => {
    if (sent.current !== filters.q) clearTimeout(timer.current)
    sent.current = filters.q
  }, [filters.q])
  const search = useCallback((value: string) => {
    setText(value)
    clearTimeout(timer.current)
    timer.current = setTimeout(() => {
      sent.current = value.trim()
      setFilters({ q: sent.current })
    }, searchDelay)
  }, [setFilters])

  // Retired sites keep the tickets closed at them, so they can be picked too, apart from the others.
  const activeSites = sites?.filter((s) => !s.retired_at) ?? []
  const retiredSites = sites?.filter((s) => s.retired_at) ?? []
  const knownSite = !filters.site || sites?.some((s) => s.id === filters.site)

  return (
    <form className="filters" role="search" aria-label={t('filters.label')}
      onSubmit={(e) => {
        e.preventDefault()
        clearTimeout(timer.current)
        setFilters({ q: text.trim() })
      }}>
      <Pills label={t('filters.state')}>
        <Pill pressed={choice === 'notClosed'} onPress={() => setFilters({ states: notClosed })}>
          {t('filters.notClosed')}
        </Pill>
        <Pill pressed={choice === 'all'} onPress={() => setFilters({ states: allStates })}>
          {t('filters.allStates')}
        </Pill>
        {choice === 'other' && <Pill pressed>{valueOf('states')}</Pill>}
      </Pills>
      {/* Asked for by the box above the queue, or by an address. */}
      {filters.atRisk && (
        <Pills label={t('filters.deadline')}>
          <Pill pressed={false} onPress={() => setFilters({ atRisk: false })}>{t('filters.deadline.any')}</Pill>
          <Pill pressed>{valueOf('atRisk')}</Pill>
        </Pills>
      )}
      {!isOnSwitch(filters.assignee) && (
        <Pills label={t('filters.assignee')}>
          <Pill pressed={false} onPress={() => setFilters({ assignee: '' })}>{t('filters.anyone')}</Pill>
          <Pill pressed>{valueOf('assignee')}</Pill>
        </Pills>
      )}
      {filters.asset && (
        <Pills label={t('filters.asset')}>
          <Pill pressed={false} onPress={() => setFilters({ asset: '' })}>{t('filters.anyAsset')}</Pill>
          <Pill pressed>{valueOf('asset')}</Pill>
        </Pills>
      )}
      <label>
        {t('filters.customer')}
        <select value={filters.customer} onChange={(e) => setFilters({ customer: e.target.value, site: '' })}>
          <option value="">{t('filters.allCustomers')}</option>
          <CustomerOptions list={customers} chosen={filters.customer} unknown={t('filters.notFound')} />
          {/* While its name cannot be read, what is in force is chosen all the same. */}
          {filters.customer && !customers && <option value={filters.customer}>{valueOf('customer')}</option>}
        </select>
      </label>
      {(filters.customer || filters.site) && (
        <label>
          {t('filters.site')}
          <select value={filters.site} onChange={(e) => setFilters({ site: e.target.value })}>
            <option value="">{t('filters.allSites')}</option>
            {activeSites.map((s) => <option key={s.id} value={s.id}>{s.name}</option>)}
            {retiredSites.length > 0 && (
              <optgroup label={t('filters.retiredSites')}>
                {retiredSites.map((s) => <option key={s.id} value={s.id}>{s.name}</option>)}
              </optgroup>
            )}
            {!knownSite && <option value={filters.site}>{valueOf('site')}</option>}
          </select>
        </label>
      )}
      <label>
        {t('filters.topic')}
        <select value={filters.topic} onChange={(e) => setFilters({ topic: e.target.value })}>
          <option value="">{t('filters.allTopics')}</option>
          <TopicOptions list={topics} chosen={filters.topic} unknown={t('filters.notFound')} />
          {filters.topic && !topics && <option value={filters.topic}>{valueOf('topic')}</option>}
        </select>
      </label>
      <label className="search">
        {t('filters.search')}
        <input type="search" value={text} placeholder={t('filters.searchPlaceholder')}
          onChange={(e) => search(e.target.value)} />
      </label>
      {!isDefault && (
        <button type="button" className="quiet" onClick={() => {
          clearTimeout(timer.current)
          onChange(reset)
          onReset()
        }}>{t('filters.reset')}</button>
      )}
    </form>
  )
}
