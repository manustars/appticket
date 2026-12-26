// The record of remote sessions (ADR 0014): every remote session and refused attempt, which nobody
// changes or deletes, for agents with access to all customers, narrowed by agent, customer, asset
// and period. The add-on's identifier matches a session to its system's own log.
import { useCallback, useState } from 'react'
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
import { Card } from './Card'
import { CompactSelect } from './CompactSelect'
import { CustomerOptions } from './FilterOptions'
import { useI18n } from './i18n/context'
import { Problem } from './Problem'
import { remoteSessionEnd } from './remoteSession'
import { assetHref, ticketHref } from './route'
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

  // While the sessions of other filters load, the last ones stay, so that the page does not jump;
  // not when they fail to load. Agents who left the help desk are no longer listed as agents, but
  // stay in the record: those met in it stay among the choices, whatever is listed next, so that
  // the agent chosen always has its name in the filter.
  const [last, setLast] = useState<RemoteSession[] | null>(null)
  const [met, setMet] = useState<ReadonlyMap<string, string>>(new Map())
  if (sessions.data && sessions.data !== last) {
    setLast(sessions.data)
    setMet(new Map([...met, ...sessions.data.map((s) => [s.agent_id, s.agent_name] as const)]))
  }
  const shown = sessions.data ?? (sessions.error === null ? last : null)
  const loading = sessions.data === null && sessions.error === null
  const agentChoices = new Map([...(agents.data ?? []).map((a) => [a.id, a.name] as const), ...met])
  const narrowed = Object.values(filters).some(Boolean)

  return (
    <Card title={t('remoteSessions.title')} actions={(
      <button type="button" className="link" onClick={() => void sessions.reload()}>{t('admin.refresh')}</button>
    )}>
      <p className="hint">{t('remoteSessions.hint')}</p>
      <form className="remote-session-filters" role="search" aria-label={t('remoteSessions.filters')}
        onSubmit={(e) => e.preventDefault()}>
        <CompactSelect label={t('remoteSessions.agent')} value={filters.agent} onChange={(agent) => change({ agent })}>
          <option value="">{t('remoteSessions.anyAgent')}</option>
          {[...agentChoices].map(([id, name]) => <option key={id} value={id}>{name}</option>)}
        </CompactSelect>
        <CompactSelect label={t('remoteSessions.customer')} value={filters.customer}
          onChange={(customer) => change({ customer, asset: '' })}>
          <option value="">{t('filters.allCustomers')}</option>
          <CustomerOptions list={customers.data} chosen={filters.customer} unknown={t('statistics.notFound')} />
        </CompactSelect>
        {filters.customer && (
          <CompactSelect label={t('remoteSessions.asset')} value={filters.asset} onChange={(asset) => change({ asset })}>
            <option value="">{t('remoteSessions.anyAsset')}</option>
            {assets.data?.map((a) => <option key={a.id} value={a.id}>{a.name}</option>)}
          </CompactSelect>
        )}
        <label className="compact-select">
          <span>{t('remoteSessions.from')}</span>
          <input type="date" value={filters.from} max={filters.to || undefined}
            onChange={(e) => change({ from: e.target.value })} />
        </label>
        <label className="compact-select">
          <span>{t('remoteSessions.to')}</span>
          <input type="date" value={filters.to} min={filters.from || undefined}
            onChange={(e) => change({ to: e.target.value })} />
        </label>
        {narrowed && (
          <button type="button" className="quiet" onClick={() => setFilters(noFilters)}>{t('remoteSessions.clear')}</button>
        )}
      </form>
      <Problem error={sessions.error ?? agents.error ?? customers.error ?? assets.error} />
      {/* Always in the page, so that screen readers hear its words when they come; seen only while
          there is no table to look at. */}
      <p className={shown?.length ? 'visually-hidden' : 'muted loading-line'} role="status">
        {loading ? t('remoteSessions.loading') : ''}
      </p>
      {sessions.data?.length === 0 && (
        <p className="empty">{narrowed ? t('remoteSessions.noMatch') : t('remoteSessions.empty')}</p>
      )}
      {shown && shown.length > 0 && (
        <div className="table-scroll" aria-busy={loading}>
          <table className="data remote-session-record">
            <thead>
              <tr>
                <th>{t('remoteSessions.started')}</th><th>{t('remoteSessions.agent')}</th>
                <th>{t('remoteSessions.asset')}</th><th>{t('remoteSessions.view')}</th>
                <th>{t('remoteSessions.ticket')}</th><th>{t('remoteSessions.outcome')}</th>
                <th>{t('remoteSessions.sessionId')}</th>
              </tr>
            </thead>
            <tbody>
              {shown.map((s) => <Row key={s.id} session={s} />)}
            </tbody>
          </table>
        </div>
      )}
      {shown?.length === listed && <p className="hint">{t('remoteSessions.limit', { count: listed })}</p>}
    </Card>
  )
}

function Row({ session: s }: { session: RemoteSession }) {
  const { t, formatTime } = useI18n()
  const none = <span className="muted">—</span>
  return (
    <tr>
      <td><time dateTime={s.started_at}>{formatTime(s.started_at)}</time></td>
      <td className="name">{s.agent_name}</td>
      <td className="asset">
        <a href={assetHref(s.asset_id)}>{s.asset_name}</a> <span className="muted">{s.customer_name}</span>
      </td>
      <td>
        {t(`remoteAccess.${s.view}`)}
        {s.addon && <> <span className="muted">{addonName(s.addon, s.addon_display_name)}</span></>}
      </td>
      <td>{s.ticket_number ? <a href={ticketHref(s.ticket_number)}>#{s.ticket_number}</a> : none}</td>
      <td className={s.refused ? 'outcome refused' : 'outcome'}><Outcome session={s} /></td>
      <td className="identifier">{s.addon_session_id ? <code>{s.addon_session_id}</code> : none}</td>
    </tr>
  )
}

/** How the attempt went: refused and why, being opened, open until its link's end, or ended. */
function Outcome({ session: s }: { session: RemoteSession }) {
  const i18n = useI18n()
  if (s.refused) return <>{i18n.t(`refusal.${s.refused}`)}</>
  if (!s.link_ends_at) return <>{i18n.t('remoteSessions.opening')}</>
  return <>{remoteSessionEnd(i18n, s, s.link_ends_at)}</>
}
