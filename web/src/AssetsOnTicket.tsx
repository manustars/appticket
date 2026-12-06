// A ticket's assets, above its conversation, so that what the computer the requester writes about
// says now is the first thing the agent sees (ADR 0015). Those with a problem come first, then those
// with a warning, the first two of them open in full: their head with remote access, the worst
// add-on's summary, a panel per add-on with its live details and the asset's other tickets. The
// others are compact rows that open on a click. The asset states and summaries come from the add-ons'
// reads of all their assets at once, through the asset list narrowed to the ticket; an open asset
// asks its own live details and tickets, a compact row nothing more. Linking and unlinking stay in
// the side column (TicketLinks.tsx).
import { useCallback, useId, useState } from 'react'
import {
  getAssetLiveDetails,
  listAssets,
  type AssetWithState,
  type OwnRefresh,
  type TicketDetail,
} from './api/client'
import { addonName, detailsFrom, inLanguage, whyOf } from './addon'
import { AddonPanel, HeadRemoteAccess } from './AssetPage'
import { AssetTickets } from './AssetTickets'
import { useI18n } from './i18n/context'
import { KindIcon } from './KindIcon'
import { RemoteAccessProblem } from './LiveDetails'
import { requesterLabel } from './people'
import { Problem } from './Problem'
import { addonsOf, offersByView } from './remoteViews'
import { assetHref } from './route'
import { useSession } from './session'
import { ticketsOfAsset } from './ticketsOfAsset'
import { useLoad } from './useAction'
import { usePoll } from './usePoll'
import { useRemoteAccess, type RemoteAccessOpener } from './useRemoteAccess'

/**
 * Asset states change over minutes, and each refresh of an open asset asks its add-ons for their
 * live details again: as the asset's page and the asset list, not more often.
 */
const refreshMs = 60_000

/** How many of the assets with a problem or a warning open by themselves. */
const openFirst = 2

/** How many of the asset's other tickets an open asset shows. */
const otherTickets = 5

/** How far up an asset comes: a problem, then a warning, then the others in the ticket's order. */
const rank = (a: AssetWithState | null) => (a?.state === 'problem' ? 0 : a?.state === 'warning' ? 1 : 2)

interface Props {
  ticket: TicketDetail
  /** After a remote access attempt from the ticket, which its conversation records. */
  onChanged: () => Promise<void>
  onSignedOut: () => void
}

/** Nothing at all for a ticket that links no asset. */
export function AssetsOnTicket(props: Props) {
  return props.ticket.assets.length === 0 ? null : <LinkedAssets {...props} />
}

function LinkedAssets({ ticket, onChanged, onSignedOut }: Props) {
  const { t } = useI18n()
  const number = ticket.number
  // Asked again when the ticket links other assets, so that linking and unlinking in the side
  // column show here, rather than each time the ticket is reloaded.
  const linked = ticket.assets.map((a) => a.id).join(' ')
  const load = useCallback(
    (ownRefresh: OwnRefresh) => (linked
      ? listAssets({ ticket: String(number), include_retired: 'true' }, ownRefresh)
      : Promise.resolve([])),
    [number, linked])
  const states = useLoad(load, onSignedOut)
  usePoll(states.reload, refreshMs)
  // The last answer stays while the assets are asked again after a link changed, so that the open
  // ones do not close meanwhile; an asset just linked shows by its name and kind until it comes.
  const [last, setLast] = useState<AssetWithState[] | null>(null)
  if (states.data && states.data !== last) setLast(states.data)
  const known = states.data ?? last
  // The agent's own opening or closing of an asset, which the refreshes leave alone.
  const [toggled, setToggled] = useState<Readonly<Record<string, boolean>>>({})

  // A stable sort: within each rank the ticket's own order.
  const rows = ticket.assets
    .map((l) => ({ linked: l, asset: known?.find((a) => a.id === l.id) ?? null }))
    .sort((x, y) => rank(x.asset) - rank(y.asset))
  const openByThemselves = new Set(
    rows.filter((r) => rank(r.asset) < 2).slice(0, openFirst).map((r) => r.linked.id))

  return (
    <section className="ticket-assets" aria-label={t('ticketAssets.label')}
      aria-busy={states.data === null && states.error === null}>
      <Problem error={states.error} />
      {rows.map(({ linked: l, asset }) => (
        <TicketAsset key={l.id} linked={l} asset={asset} ticketNumber={number}
          open={toggled[l.id] ?? openByThemselves.has(l.id)}
          onToggle={(open) => setToggled((was) => ({ ...was, [l.id]: open }))}
          onChanged={onChanged} onSignedOut={onSignedOut} />
      ))}
    </section>
  )
}

/**
 * One of the ticket's assets: a compact row with its kind, site, asset state and why, or open in
 * full. The button that opens and closes it stays where it is, and keeps the focus.
 */
function TicketAsset({ linked, asset: a, ticketNumber, open, onToggle, onChanged, onSignedOut }: {
  linked: TicketDetail['assets'][number]
  /** What the asset list says of it; null until it comes, or when it could not be read. */
  asset: AssetWithState | null
  ticketNumber: number
  open: boolean
  onToggle: (open: boolean) => void
  onChanged: () => Promise<void>
  onSignedOut: () => void
}) {
  const { t, locale } = useI18n()
  const { can } = useSession()
  const id = useId()
  const addons = a ? addonsOf(a) : []
  // An open asset's add-ons are asked about it while it is active and an add-on supplies it or is
  // linked to it, as on its page; a compact row asks nothing.
  const asks = open && a !== null && !a.retired_at && addons.length > 0
  const loadLive = useCallback(
    (ownRefresh: OwnRefresh) => (asks ? getAssetLiveDetails(linked.id, ownRefresh) : Promise.resolve(null)),
    [asks, linked.id])
  const live = useLoad(loadLive, onSignedOut)
  const loadTickets = useCallback(
    (ownRefresh: OwnRefresh) => (open
      ? ticketsOfAsset(linked.id, ownRefresh)
        .then((tickets) => tickets.filter((other) => other.number !== ticketNumber).slice(0, otherTickets))
      : Promise.resolve([])),
    [open, linked.id, ticketNumber])
  const tickets = useLoad(loadTickets, onSignedOut)
  usePoll((ownRefresh) => Promise.all([live.reload(ownRefresh), tickets.reload(ownRefresh)]), refreshMs)
  const opener = useRemoteAccess(onSignedOut)

  const name = a?.name ?? linked.name
  const why = a && whyOf(a)
  const summary = why?.summary ? inLanguage(why.summary, locale) : null
  // The core answers nothing at all when it asks none of the add-ons, as for an offboarded
  // customer's assets.
  const notAsked = asks && live.data?.length === 0
  const offers = asks && can('assets.remote_control')
    ? offersByView(addons, (addon) => detailsFrom(live, addon)?.remote_access)
    : []
  // Opened from the ticket, whose conversation records the attempt, opened or refused.
  const fromTicket: RemoteAccessOpener = {
    ...opener,
    open: (assetId, addon, view) => opener.open(assetId, addon, view, ticketNumber).finally(() => void onChanged()),
  }
  const sub = [
    a?.kind ?? linked.kind,
    a?.at_site?.name,
    open && a?.holder && t('ticketAssets.heldBy', { holder: requesterLabel(t, a.holder.name, a.holder.address) }),
  ].filter(Boolean).join(', ')

  return (
    <section className={`ticket-asset${open ? ' open' : ''}${a?.state ? ` state-${a.state}` : ''}`}
      aria-labelledby={`${id}-name`}>
      <div className="ticket-asset-head">
        {/* Left out for screen readers: the kind is in words under the name. */}
        {a && <span aria-hidden="true"><KindIcon icon={a.kind_icon} name={a.kind} /></span>}
        <div className="ticket-asset-who">
          <h2 id={`${id}-name`}><a href={assetHref(linked.id)}>{name}</a></h2>
          <StateWord asset={a} />
          <p className="ticket-asset-sub">
            {sub}
            {!open && why && <> · {addonName(why.addon)}{summary && <>: {summary}</>}</>}
          </p>
        </div>
        {offers.length > 0 && <HeadRemoteAccess assetId={linked.id} offers={offers} opener={fromTicket} />}
        <button type="button" className="ticket-asset-toggle" aria-expanded={open}
          aria-controls={open ? `${id}-details` : undefined}
          aria-label={t(open ? 'ticketAssets.hideDetailsOf' : 'ticketAssets.showDetailsOf', { name })}
          onClick={() => onToggle(!open)}>
          {open ? t('ticketAssets.hideDetails') : t('ticketAssets.showDetails')}
        </button>
      </div>
      {open && (
        <div id={`${id}-details`} className="ticket-asset-body">
          {why && (
            <p className="ticket-asset-why">
              <strong>{addonName(why.addon)}</strong>{summary && <>: {summary}</>}
            </p>
          )}
          <RemoteAccessProblem opener={opener} />
          <Problem error={live.error} />
          {a?.retired_at && <p className="hint">{t('asset.retiredHint')}</p>}
          {a && addons.length === 0 && <p className="hint">{t('asset.noAddons')}</p>}
          {notAsked && <p className="hint">{t('asset.notAsked')}</p>}
          {a && asks && !notAsked && (
            <div className="ticket-asset-addons">
              {addons.map((addon) => (
                <AddonPanel key={addon} asset={a} addon={addon} details={detailsFrom(live, addon)} level={3}
                  ticketNumber={ticketNumber} onAttempted={() => void onChanged()} onSignedOut={onSignedOut} />
              ))}
            </div>
          )}
          <AssetTickets assetId={linked.id} tickets={tickets} onTicket />
        </div>
      )}
    </section>
  )
}

/**
 * The asset state in a word beside its shape; the date of a retired asset, whose add-ons are not
 * asked; that it has no add-ons, or no state from them. Nothing until the asset list has come.
 */
function StateWord({ asset: a }: { asset: AssetWithState | null }) {
  const { t, formatTime } = useI18n()
  if (!a) return null
  if (a.retired_at) return <span className="marker retired">{t('assets.retired', { date: formatTime(a.retired_at) })}</span>
  if (!a.state) {
    return <span className="muted">{addonsOf(a).length === 0 ? t('assetList.noAddons') : t('asset.noState')}</span>
  }
  return (
    <span className={`asset-state state-${a.state}`}>
      <span className="visually-hidden">{t('asset.stateLabel')} </span>
      {t(`assetState.${a.state}`)}
    </span>
  )
}
