// What one add-on says of an asset now, on the asset's page and in the details of a ticket's assets.
import { useId } from 'react'
import type { AssetLiveDetails, AssetWithState } from './api/client'
import { addonName, displayNameOn, inLanguage } from './addon'
import { Card } from './Card'
import { useI18n } from './i18n/context'
import { LiveProblems, LiveValues } from './LiveDetails'
import { RemoteAccess } from './RemoteAccess'
import { useSession } from './session'
import { AssetStateMark } from './StateMark'
import { Tag } from './Tag'

/**
 * What one add-on says of the asset now, as its live details: its state, every value and link it
 * gives, and the views of remote access it offers to the agents whose role allows it: a card of the
 * asset's page. On a ticket (`onTicket`) the asset's card has said its problems and its measures and
 * has the views' buttons (AssetsOnTicket.tsx): the panel is a part of that card and says the rest,
 * under the card's heading.
 */
export function AddonPanel({ asset: a, addon, details, onTicket = false, now, onAttempted, onSignedOut }: {
  asset: AssetWithState
  addon: string
  /** Undefined while it is asked; null when it did not answer in time, or could not. */
  details: AssetLiveDetails['details'] | undefined
  onTicket?: boolean
  /** What its times are counted from: one instant for the whole page or card. */
  now: number
  /** A view was asked of the add-on, whether it opened or was refused: both are recorded. */
  onAttempted?: () => void
  onSignedOut: () => void
}) {
  const { t, locale } = useI18n()
  const { can } = useSession()
  const id = useId()
  const name = addonName(addon, displayNameOn(a, addon))
  // Beside its name: Source or Linked, then its state.
  const standing = (
    <>
      <Tag>{addon === a.source_addon ? t('asset.source') : t('asset.linked')}</Tag>
      {details === undefined ? (
        <span className="muted">{t('liveDetails.asking', { addon: name })}</span>
      ) : details === null ? (
        <Tag tone="ended">{t('asset.unavailable')}</Tag>
      ) : (
        <AssetStateMark state={details.state}>{t(`liveDetails.${details.state}`)}</AssetStateMark>
      )}
    </>
  )
  const content = (
    <>
      {details === null && <p className="hint">{t('asset.unavailableHint')}</p>}
      {details && !onTicket && <LiveProblems details={details} now={now} />}
      {details && <LiveValues details={details} part={onTicket ? 'others' : undefined} now={now} />}
      {details && details.links.length > 0 && (
        <ul className="items">
          {details.links.map((l, i) => (
            <li key={i}>
              <a href={l.url} target="_blank" rel="noopener noreferrer">{inLanguage(l.label, locale)}</a>
            </li>
          ))}
        </ul>
      )}
      {!onTicket && details?.remote_access && can('assets.remote_control') && (
        <RemoteAccess assetId={a.id} addon={addon} offered={details.remote_access}
          onAttempted={onAttempted} onSignedOut={onSignedOut} />
      )}
    </>
  )
  if (!onTicket) return <Card title={name} actions={standing} className="addon-card">{content}</Card>
  return (
    <section aria-labelledby={`${id}-title`}>
      <div className="addon-head"><h4 id={`${id}-title`}>{name}</h4>{standing}</div>
      {content}
    </section>
  )
}
