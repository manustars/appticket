import { useCallback, useEffect, useRef, useState } from 'react'
import {
  getAsset,
  getCustomer,
  listAgents,
  listAllCustomers,
  listTopics,
  Refused,
  type AgentEntry,
  type CustomerDetail,
  type CustomerSummary,
  type TicketState,
  type TicketSummary,
  type Topic,
} from './api/client'
import { shortTime } from './dates'
import { DepartedMarker } from './DepartedMarker'
import { useI18n } from './i18n/context'
import { inLocale } from './i18n/locale'
import { Instant } from './Instant'
import { NewTicket } from './NewTicket'
import { PageHead } from './PageHead'
import { Pill, Pills } from './Pills'
import { TopicPath } from './TopicPicker'
import { flatten, sortedByName } from './topicTree'
import { breakAfterAt } from './people'
import {
  allStates,
  defaultFilters,
  go,
  notClosed,
  parseRoute,
  replace,
  ticketHref,
  ticketsHref,
  type TicketFilters,
} from './route'
import { useSession } from './session'
import { useLoad } from './useAction'
import { useNow } from './useNow'

/** How long typing pauses before the search is sent. */
const searchDelay = 300

interface Props {
  filters: TicketFilters
  /** null until the first answer for these filters arrives. */
  tickets: TicketSummary[] | null
  /** Why the list could not be loaded, or null. */
  error: unknown
  onSignedOut: () => void
}

export function Tickets({ filters, tickets, error, onSignedOut }: Props) {
  const { t } = useI18n()
  const filtered = ticketsHref(filters) !== ticketsHref({ ...defaultFilters, states: allStates })
  const [opening, setOpening] = useState(false)
  // Opening tickets by hand is a permission of its own; reading the list is not.
  const canOpen = useSession().can('tickets.open')
  return (
    <div className="tickets-screen">
      <PageHead title={t('desk.tickets')} line={tickets && <CountLine tickets={tickets} />}
        actions={canOpen && !opening && (
        <button type="button" className="new-ticket" onClick={() => setOpening(true)}>{t('tickets.new')}</button>
      )} />
      <TicketFilterBar filters={filters} onSignedOut={onSignedOut} />
      {canOpen && opening && (
        // A customer picked in the filter is the likely one for the new ticket.
        <NewTicket customerId={filters.customer} onCancel={() => setOpening(false)} onSignedOut={onSignedOut} />
      )}
      {error !== null && (
        <p className="error" role="alert">
          {error instanceof Refused ? error.message : t('error.loadFailed')}
        </p>
      )}
      {tickets !== null && tickets.length === 0 && (
        <p className="empty">{filtered ? t('tickets.noMatch') : t('tickets.empty')}</p>
      )}
      {tickets !== null && tickets.length > 0 && (
        // In a narrow window the table scrolls on its own, under the filters, rather than the page.
        <div className="table-scroll"><TicketTable tickets={tickets} /></div>
      )}
    </div>
  )
}

/**
 * The state of the queue among the tickets listed: how many are not closed, and how many of those
 * are unassigned (a closed ticket is no work left, assigned or not). The core lists at most 200, the
 * most recently updated, so this counts those (as the sidebar's count does).
 */
function CountLine({ tickets }: { tickets: TicketSummary[] }) {
  const { t } = useI18n()
  const notClosed = tickets.filter((ticket) => ticket.state !== 'closed')
  return t('tickets.countLine', {
    notClosed: t('tickets.notClosedCount', { count: notClosed.length }),
    unassigned: t('tickets.unassignedCount', { count: notClosed.filter((ticket) => !ticket.assignee_name).length }),
  })
}

/**
 * Tickets as rows, each a link to its ticket; resolved and closed ones dimmed (index.css). The
 * requester goes under the title, so that a narrow window leaves the title its width; a ticket
 * without one, for example planned work or one an add-on opened, has no line there, and neither
 * has any ticket with `withRequester` false, as on the requester's own page. The topic, by its
 * path in the agent's language and marked when retired, customer, sites and assignee wrap too, so
 * that the table fits a narrower window before it scrolls. When each was updated reads in short,
 * its exact time when pressed.
 */
export function TicketTable({ tickets, withRequester = true }: { tickets: TicketSummary[]; withRequester?: boolean }) {
  const { t, locale } = useI18n()
  // Kept current, so that a list left open overnight no longer reads yesterday's times as today's.
  const now = useNow(true)
  return (
    <table className="tickets">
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
            <td className="title">
              <a href={ticketHref(ticket.number)}>{ticket.title}</a>
              {withRequester && (ticket.requester_email || ticket.requester_departed) && (
                // A departed requester whose addresses passed to someone else has none left.
                <span className="requester">
                  <span className="visually-hidden">{t('tickets.requester')}: </span>
                  {ticket.requester_email ? breakAfterAt(ticket.requester_email) : '—'}
                  {ticket.requester_departed && <DepartedMarker />}
                </span>
              )}
            </td>
            <td className="wraps">{ticket.topic ? <TopicPath topic={ticket.topic} /> : '—'}</td>
            <td className="wraps">{ticket.customer_name}</td>
            <td className="wraps">{ticket.sites.length > 0 ? ticket.sites.map((s) => s.name).join(', ') : '—'}</td>
            <td className="wraps">{ticket.assignee_name ?? '—'}</td>
            <td><span className={`state ${ticket.state}`}>{t(`state.${ticket.state}`)}</span></td>
            <td><span className={`priority ${ticket.priority}`}>{t(`priority.${ticket.priority}`)}</span></td>
            <td className="when"><Instant at={ticket.updated_at}>{shortTime(ticket.updated_at, now, locale)}</Instant></td>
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

/** The pills an assignee is picked with; an agent's id comes only from an address. */
const assigneePills = [['', 'filters.anyone'], ['me', 'filters.me'], ['none', 'filters.unassigned']] as const

/** The filters in the address now, which may be newer than the ones this render saw. */
function currentFilters(): TicketFilters {
  const route = parseRoute(window.location.hash)
  return route.view === 'tickets' ? route.filters : defaultFilters
}

/**
 * Changes the address in place: going back leaves the list rather than undoing each filter, and
 * the list it returns to keeps its filters.
 */
function setFilters(change: Partial<TicketFilters>) {
  replace(ticketsHref({ ...currentFilters(), ...change }))
}

const loadCustomers = () => listAllCustomers()
const loadTopics = () => listTopics()

function TicketFilterBar({ filters, onSignedOut }: { filters: TicketFilters; onSignedOut: () => void }) {
  const { t, locale } = useI18n()
  // Agents are named only for an agent's id in the address; the pills need none.
  const byAgent = !assigneePills.some(([value]) => value === filters.assignee)
  const loadAgents = useCallback(() => (byAgent ? listAgents() : Promise.resolve([])), [byAgent])
  const agents = useLoad<AgentEntry[]>(loadAgents, onSignedOut)
  const customers = useLoad<CustomerSummary[]>(loadCustomers, onSignedOut)
  // A site is picked among the chosen customer's: site names are only unique within a customer.
  const loadSites = useCallback(
    () => (filters.customer ? getCustomer(filters.customer).then((c) => c.sites) : Promise.resolve([])),
    [filters.customer])
  const sites = useLoad<CustomerDetail['sites']>(loadSites, onSignedOut)
  // An asset is named only for an asset's id in the address, which its page and the asset list
  // link to: the bar has no list of assets to pick from.
  const loadAsset = useCallback(
    () => (filters.asset ? getAsset(filters.asset).then((a) => a.name) : Promise.resolve(null)),
    [filters.asset])
  const assetName = useLoad<string | null>(loadAsset, onSignedOut)
  const topics = useLoad<Topic[]>(loadTopics, onSignedOut)
  const choice = stateChoice(filters.states)
  const isDefault = ticketsHref(filters) === ticketsHref(defaultFilters)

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
  const search = useCallback((value: string) => {
    setText(value)
    clearTimeout(timer.current)
    timer.current = setTimeout(() => setFilters({ q: value.trim() }), searchDelay)
  }, [])

  // Offboarded customers keep their history, so they can be picked too, apart from the others.
  const active = customers.data?.filter((c) => !c.offboarded_at) ?? []
  const offboarded = customers.data?.filter((c) => c.offboarded_at) ?? []
  const knownCustomer = !filters.customer || customers.data?.some((c) => c.id === filters.customer)
  // Retired sites keep the tickets closed at them, so they can be picked too, apart from the others.
  const activeSites = sites.data?.filter((s) => !s.retired_at) ?? []
  const retiredSites = sites.data?.filter((s) => s.retired_at) ?? []
  const knownSite = !filters.site || sites.data?.some((s) => s.id === filters.site)
  const agentName = agents.data?.find((a) => a.id === filters.assignee)?.name
  // Retired topics stay on their tickets, so they can be picked too, apart from the others; picking
  // one gives its tickets and those of the topics under it.
  const allTopics = topics.data ? flatten(sortedByName(topics.data, locale)).map(({ topic }) => topic) : []
  const activeTopics = allTopics.filter((x) => !x.retired_at)
  const retiredTopics = allTopics.filter((x) => x.retired_at)
  const knownTopic = !filters.topic || allTopics.some((x) => x.id === filters.topic)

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
        {choice === 'other' && <Pill pressed>{filters.states.map((s) => t(`state.${s}`)).join(', ')}</Pill>}
      </Pills>
      <Pills label={t('filters.assignee')}>
        {assigneePills.map(([value, label]) => (
          <Pill key={value} pressed={filters.assignee === value} onPress={() => setFilters({ assignee: value })}>
            {t(label)}
          </Pill>
        ))}
        {byAgent && <Pill pressed>{agentName ?? filters.assignee}</Pill>}
      </Pills>
      {filters.asset && (
        // An asset outside the agent's customer access reads as one that does not exist: by its id.
        <Pills label={t('filters.asset')}>
          <Pill pressed={false} onPress={() => setFilters({ asset: '' })}>{t('filters.anyAsset')}</Pill>
          <Pill pressed>{assetName.data ?? (assetName.error ? filters.asset : '…')}</Pill>
        </Pills>
      )}
      <label>
        {t('filters.customer')}
        <select value={filters.customer} onChange={(e) => setFilters({ customer: e.target.value, site: '' })}>
          <option value="">{t('filters.allCustomers')}</option>
          {active.map((c) => (
            <option key={c.id} value={c.id}>{c.is_help_desk ? t('customer.helpDesk', { name: c.name }) : c.name}</option>
          ))}
          {offboarded.length > 0 && (
            <optgroup label={t('filters.offboarded')}>
              {offboarded.map((c) => <option key={c.id} value={c.id}>{c.name}</option>)}
            </optgroup>
          )}
          {!knownCustomer && customers.data && <option value={filters.customer}>{filters.customer}</option>}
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
            {!knownSite && sites.data && <option value={filters.site}>{filters.site}</option>}
          </select>
        </label>
      )}
      <label>
        {t('filters.topic')}
        <select value={filters.topic} onChange={(e) => setFilters({ topic: e.target.value })}>
          <option value="">{t('filters.allTopics')}</option>
          {activeTopics.map((x) => <option key={x.id} value={x.id}>{inLocale(x.path, locale)}</option>)}
          {retiredTopics.length > 0 && (
            <optgroup label={t('filters.retiredTopics')}>
              {retiredTopics.map((x) => <option key={x.id} value={x.id}>{inLocale(x.path, locale)}</option>)}
            </optgroup>
          )}
          {!knownTopic && topics.data && <option value={filters.topic}>{filters.topic}</option>}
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
          replace(ticketsHref(defaultFilters))
        }}>{t('filters.reset')}</button>
      )}
    </form>
  )
}
