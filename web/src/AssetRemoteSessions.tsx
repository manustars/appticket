// An asset's remote sessions and refused attempts on its page (ADR 0014): every agent with access
// to its customer reads them, whatever the role allows, 20 at a time, the most recent first.
import { useId } from 'react'
import { addonName } from './addon'
import type { AssetRemoteSession } from './api/client'
import { useI18n } from './i18n/context'
import { Problem } from './Problem'
import { remoteSessionEnd } from './remoteSession'
import { ticketHref } from './route'
import { remoteSessionsPage, type AssetRemoteSessionsList } from './useAssetRemoteSessions'

/** The panel of the asset's remote sessions, each with how it went, and Show 20 more. */
export function AssetRemoteSessions({ list }: { list: AssetRemoteSessionsList }) {
  const { t } = useI18n()
  const id = useId()
  const { read } = list
  return (
    <section className="panel" aria-labelledby={`${id}-title`}>
      <h2 id={`${id}-title`}>{t('remoteSessions.title')}</h2>
      <Problem error={list.error} />
      {read?.entries.length === 0 && <p className="empty">{t('asset.noRemoteSessions')}</p>}
      {read && read.entries.length > 0 && (
        <ul className="remote-sessions">
          {read.entries.map((s) => <Entry key={s.id} session={s} />)}
        </ul>
      )}
      {read?.next && (
        <button type="button" className="link" disabled={list.busy} onClick={() => void list.more()}>
          {t('asset.moreRemoteSessions', { count: remoteSessionsPage })}
        </button>
      )}
    </section>
  )
}

/**
 * Who opened which view, through which add-on and from which ticket, when, and how it went: refused
 * and why, in words beside the danger colour, being opened, open until its link's end, or ended.
 */
function Entry({ session: s }: { session: AssetRemoteSession }) {
  const i18n = useI18n()
  const { t, rich, formatTime } = i18n
  let outcome: string
  if (s.refused) outcome = t(`refusal.${s.refused}`)
  else if (!s.link_ends_at) outcome = t('remoteSessions.opening')
  else outcome = remoteSessionEnd(i18n, s, s.link_ends_at)
  const ticket = s.ticket_number
  return (
    <li>
      <p>
        <strong>{s.agent_name}</strong>, {t(`remoteAccess.${s.view}`)}
        {s.addon && <span className="muted"> {t('asset.remoteSessionThrough', { addon: addonName(s.addon, s.addon_display_name) })}</span>}
        {ticket != null && (
          <>, {rich('asset.remoteSessionFrom', {
            number: ticket,
            link: (inner) => <a href={ticketHref(ticket)}>{inner}</a>,
          })}</>
        )}
      </p>
      <time className="when" dateTime={s.started_at}>{formatTime(s.started_at)}</time>
      <p className={s.refused ? 'outcome refused' : 'outcome'}>{outcome}</p>
    </li>
  )
}
