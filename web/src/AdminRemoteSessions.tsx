// The record of remote sessions (ADR 0014): every remote session and refused attempt, which nobody
// changes or deletes, for agents with access to all customers, narrowed by agent, customer, asset
// and period. The add-on's identifier matches a session to its system's own log.
import { useCallback, useId, useState } from 'react'
import { addonName } from './addon'
import {
  listAgents,
  listAllCustomers,
  listCustomerAssets,
  listRemoteSessions,
  type AgentEntry,
  type Asset,
  type CustomerSummary,
  type RemoteSession,
  type RemoteSessionQuery,
} from './api/client'
import { useI18n } from './i18n/context'
import { Problem } from './Problem'
import { ticketHref } from './route'
import { useLoad } from './useAction'

/** The most the core lists at once (`remote_access::MAX_LISTED`). */
const listed = 500

const loadAgents = () => listAgents()
const loadCustomers = () => listAllCustomers()

/** What the filters say, as picked: ids, and days as `YYYY-MM-DD` in the agent's time zone. */
interface Filters {
  agent: string
  customer: string
  asset: string
  from: string
  to: string
}

const noFilters: Filters = { agent: '', customer: '', asset: '', from: '', to: '' }

/** Midnight at the start of `day` in the agent's time zone, as the core reads a time. */
const startOf = (day: string) => new Date(`${day}T00:00:00`).toISOString()

/** The core's query: from the start of the first day to the end of the last, both included. */
function query(filters: Filters): RemoteSessionQuery {
  let to: string | undefined
  if (filters.to) {
    const next = new Date(`${filters.to}T00:00:00`)
    next.setDate(next.getDate() + 1)
    to = next.toISOString()
  }
  return {
    agent: filters.agent || undefined,
    customer: filters.customer || undefined,
    asset: filters.asset || undefined,
    from: filters.from ? startOf(filters.from) : undefined,
    to,
  }
}

export function AdminRemoteSessions({ onSignedOut }: { onSignedOut: () => void }) {
  const { t } = useI18n()
  const id = useId()
  const [filters, setFilters] = useState<Filters>(noFilters)
  const load = useCallback(() => listRemoteSessions(query(filters)), [filters])
  const sessions = useLoad(load, onSignedOut)
  const agents = useLoad<AgentEntry[]>(loadAgents, onSignedOut)
  const customers = useLoad<CustomerSummary[]>(loadCustomers, onSignedOut)
  // An asset is picked among the chosen customer's, retired ones included.
  const loadAssets = useCallback(
    () => (filters.customer ? listCustomerAssets(filters.customer) : Promise.resolve([])),
    [filters.customer])
  const assets = useLoad<Asset[]>(loadAssets, onSignedOut)
  const change = (part: Partial<Filters>) => setFilters((before) => ({ ...before, ...part }))

  // Agents who left the help desk are no longer listed as agents, but stay in the record.
  const agentChoices = new Map((agents.data ?? []).map((a) => [a.id, a.name]))
  for (const s of sessions.data ?? []) if (!agentChoices.has(s.agent_id)) agentChoices.set(s.agent_id, s.agent_name)

  return (
    <section className="panel" aria-labelledby={`${id}-title`}>
      <div className="title-row">
        <h2 id={`${id}-title`}>{t('remoteSessions.title')}</h2>
        <button type="button" className="link" onClick={() => void sessions.reload()}>
          {t('admin.refresh')}
        </button>
      </div>
      <p className="hint">{t('remoteSessions.hint')}</p>
      <form className="filters" role="search" aria-label={t('remoteSessions.filters')}
        onSubmit={(e) => e.preventDefault()}>
        <label>
          {t('remoteSessions.agent')}
          <select value={filters.agent} onChange={(e) => change({ agent: e.target.value })}>
            <option value="">{t('remoteSessions.anyAgent')}</option>
            {[...agentChoices].map(([agentId, name]) => <option key={agentId} value={agentId}>{name}</option>)}
          </select>
        </label>
        <label>
          {t('remoteSessions.customer')}
          <select value={filters.customer} onChange={(e) => change({ customer: e.target.value, asset: '' })}>
            <option value="">{t('filters.allCustomers')}</option>
            {customers.data?.map((c) => (
              <option key={c.id} value={c.id}>{c.is_help_desk ? t('customer.helpDesk', { name: c.name }) : c.name}</option>
            ))}
          </select>
        </label>
        {filters.customer && (
          <label>
            {t('remoteSessions.asset')}
            <select value={filters.asset} onChange={(e) => change({ asset: e.target.value })}>
              <option value="">{t('remoteSessions.anyAsset')}</option>
              {assets.data?.map((a) => <option key={a.id} value={a.id}>{a.name}</option>)}
            </select>
          </label>
        )}
        <label>
          {t('remoteSessions.from')}
          <input type="date" value={filters.from} max={filters.to || undefined}
            onChange={(e) => change({ from: e.target.value })} />
        </label>
        <label>
          {t('remoteSessions.to')}
          <input type="date" value={filters.to} min={filters.from || undefined}
            onChange={(e) => change({ to: e.target.value })} />
        </label>
        {Object.values(filters).some(Boolean) && (
          <button type="button" className="link" onClick={() => setFilters(noFilters)}>
            {t('remoteSessions.clear')}
          </button>
        )}
      </form>
      <Problem error={sessions.error ?? agents.error ?? customers.error ?? assets.error} />
      {sessions.data?.length === 0 && <p className="empty">{t('remoteSessions.empty')}</p>}
      {sessions.data && sessions.data.length > 0 && (
        <table className="data">
          <thead>
            <tr>
              <th>{t('remoteSessions.started')}</th><th>{t('remoteSessions.agent')}</th>
              <th>{t('remoteSessions.asset')}</th><th>{t('remoteSessions.view')}</th>
              <th>{t('remoteSessions.ticket')}</th><th>{t('remoteSessions.outcome')}</th>
              <th>{t('remoteSessions.sessionId')}</th>
            </tr>
          </thead>
          <tbody>
            {sessions.data.map((s) => <Row key={s.id} session={s} />)}
          </tbody>
        </table>
      )}
      {sessions.data?.length === listed && <p className="hint">{t('remoteSessions.limit', { count: listed })}</p>}
    </section>
  )
}

function Row({ session: s }: { session: RemoteSession }) {
  const { t, formatTime } = useI18n()
  const none = <span className="muted">—</span>
  return (
    <tr className={s.refused ? 'refused' : ''}>
      <td><time dateTime={s.started_at}>{formatTime(s.started_at)}</time></td>
      <td>{s.agent_name}</td>
      <td>
        {s.asset_name} <span className="muted">{s.customer_name}</span>
      </td>
      <td>
        {t(`remoteAccess.${s.view}`)}
        {s.addon && <> <span className="muted">{addonName(s.addon)}</span></>}
      </td>
      <td>{s.ticket_number ? <a href={ticketHref(s.ticket_number)}>#{s.ticket_number}</a> : none}</td>
      <td><Outcome session={s} /></td>
      <td>{s.addon_session_id ? <code>{s.addon_session_id}</code> : none}</td>
    </tr>
  )
}

/** How the attempt went: refused and why, being opened, open until its link's end, or ended. */
function Outcome({ session: s }: { session: RemoteSession }) {
  const { t, formatTime } = useI18n()
  if (s.refused) return <>{t(`refusal.${s.refused}`)}</>
  if (!s.link_ends_at) return <>{t('remoteSessions.opening')}</>
  if (s.ended_at) {
    return <>{t(s.ended_by === 'link_end' ? 'remoteSessions.endedAtLinkEnd' : 'remoteSessions.ended',
      { time: formatTime(s.ended_at) })}</>
  }
  return <>{t('remoteSessions.openUntil', { time: formatTime(s.link_ends_at) })}</>
}
