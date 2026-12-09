// A ticket's assets, above its conversation, so that what the computer the requester writes about
// says now is the first thing the agent sees (ADR 0015). Those with a problem come first, then those
// with a warning, the first two of them open in full: their head with remote access, the worst
// add-on's summary (an ok asset's too, without a tint), a panel per add-on with its live details and
// the asset's other tickets. The others are compact rows that open on a click, with the same
// summary and the names of the open problems their add-ons' live details list. The asset states
// and summaries come from the add-ons' reads of all their assets at once, through the asset list
// narrowed to the ticket; the live details of all the ticket's assets come in one read of the
// ticket's, which the open assets and the compact rows share; an open asset asks for its other
// tickets besides. Linking and unlinking stay in the side column (TicketLinks.tsx).
import { useCallback, useId, useState } from 'react'
import {
  getTicketAssetLiveDetails,
  listAssets,
  type AssetLiveDetails,
  type AssetWithState,
  type OwnRefresh,
  type TicketDetail,
} from './api/client'
import { addonName, detailsFrom, displayNameOn, inLanguage, summaryOf } from './addon'
import { AddonPanel } from './AddonPanel'
import { AssetStateWord } from './AssetStateWord'
import { AssetTickets } from './AssetTickets'
import { useI18n } from './i18n/context'
import { KindIcon } from './KindIcon'
import { LiveProblems } from './LiveDetails'
import { HeadRemoteAccess, RemoteAccessProblem } from './RemoteAccess'
import { requesterLabel } from './people'
import { Problem } from './Problem'
import { addonsOf, offersByView } from './remoteViews'
import { assetHref } from './route'
import { useSession } from './session'
import { ticketsOfAsset } from './ticketsOfAsset'
import { useLoad, type Loaded } from './useAction'
import { usePoll } from './usePoll'
import { useRemoteAccess, type RemoteAccessOpener } from './useRemoteAccess'

/**
 * Asset states change over minutes, and each refresh asks the add-ons for the live details of the
 * ticket's assets again: as the asset's page and the asset list, not more often.
 */
const refreshMs = 60_000

/** How many of the assets with a problem or a warning open by themselves. */
const openFirst = 2

/** How many of the asset's other tickets an open asset shows. */
const otherTickets = 5

/** How far up an asset comes: a problem, then a warning, then the others in the ticket's order. */
const rank = (a: AssetWithState | null) => (a?.state === 'problem' ? 0 : a?.state === 'warning' ? 1 : 2)

/** An asset with a problem or a warning, which may open by itself. */
const needsAttention = (a: AssetWithState | null) => a?.state === 'problem' || a?.state === 'warning'

/** The ticket's read of its assets' live details, narrowed to one asset: its entries, one per add-on asked. */
type AssetLive = Pick<Loaded<AssetLiveDetails[] | null>, 'data' | 'error'>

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
  // The live details of all the ticket's assets in one read, rather than one per asset: the open
  // ones draw them in full, the compact rows name the open problems they list.
  const loadLive = useCallback(
    (ownRefresh: OwnRefresh) => (linked ? getTicketAssetLiveDetails(number, ownRefresh) : Promise.resolve([])),
    [number, linked])
  const live = useLoad(loadLive, onSignedOut)
  usePoll((ownRefresh) => Promise.all([states.reload(ownRefresh), live.reload(ownRefresh)]), refreshMs)
  // The last answers stay while the assets are asked again after a link changed, so that the open
  // ones do not close or go back to being asked meanwhile; an asset just linked shows by its name
  // and kind until it comes.
  const [last, setLast] = useState<AssetWithState[] | null>(null)
  if (states.data && states.data !== last) setLast(states.data)
  const known = states.data ?? last
  const [lastLive, setLastLive] = useState<{ linked: string; data: AssetLiveDetails[] } | null>(null)
  if (live.data && live.data !== lastLive?.data) setLastLive({ linked, data: live.data })
  const liveOf = (id: string): AssetLive => {
    const read = live.data ?? (lastLive?.linked.split(' ').includes(id) ? lastLive.data : null)
    return { data: read && read.filter((d) => d.asset_id === id), error: live.error }
  }
  // The agent's own opening or closing of an asset, which the refreshes leave alone.
  const [toggled, setToggled] = useState<Readonly<Record<string, boolean>>>({})

  // A stable sort: within each rank the ticket's own order.
  const rows = ticket.assets
    .map((l) => ({ linked: l, asset: known?.find((a) => a.id === l.id) ?? null }))
    .sort((x, y) => rank(x.asset) - rank(y.asset))
  const openByThemselves = new Set(
    rows.filter((r) => needsAttention(r.asset)).slice(0, openFirst).map((r) => r.linked.id))

  return (
    <section className="ticket-assets" aria-label={t('ticketAssets.label')}
      aria-busy={states.data === null && states.error === null}>
      <Problem error={states.error} />
      {rows.map(({ linked: l, asset }) => (
        <TicketAsset key={l.id} linked={l} asset={asset} live={liveOf(l.id)} ticketNumber={number}
          open={toggled[l.id] ?? openByThemselves.has(l.id)}
          onToggle={(open) => setToggled((was) => ({ ...was, [l.id]: open }))}
          onChanged={onChanged} onSignedOut={onSignedOut} />
      ))}
    </section>
  )
}

/**
 * One of the ticket's assets: a compact row with its kind, site, asset state and why, and the names
 * of the open problems its add-ons list; or open in full. The button that opens and closes it stays
 * where it is, and keeps the focus.
 */
function TicketAsset({ linked, asset: a, live, ticketNumber, open, onToggle, onChanged, onSignedOut }: {
  linked: TicketDetail['assets'][number]
  /** What the asset list says of it; null until it comes, or when it could not be read. */
  asset: AssetWithState | null
  /** Its live details, from the ticket's read of all its assets'. */
  live: AssetLive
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
  // Its add-ons are asked about it while it is active and an add-on supplies it or is linked to
  // it, as on its page.
  const asked = a !== null && !a.retired_at && addons.length > 0
  const loadTickets = useCallback(
    (ownRefresh: OwnRefresh) => (open
      ? ticketsOfAsset(linked.id, ownRefresh)
        .then((tickets) => tickets.filter((other) => other.number !== ticketNumber).slice(0, otherTickets))
      : Promise.resolve([])),
    [open, linked.id, ticketNumber])
  const tickets = useLoad(loadTickets, onSignedOut)
  usePoll(tickets.reload, refreshMs)
  const opener = useRemoteAccess(onSignedOut)

  const name = a?.name ?? linked.name
  // Why it has a problem or a warning, on its state's tint (index.css); what an add-on says of an
  // ok one, without a tint, as colour marks only what needs the agent.
  const why = a && summaryOf(a)
  const summary = why?.summary ? inLanguage(why.summary, locale) : null
  // The core answers nothing at all when it asks none of the add-ons, as for an offboarded
  // customer's assets.
  const notAsked = asked && live.data?.length === 0
  const offers = open && asked && can('assets.remote_control')
    ? offersByView(addons, (addon) => detailsFrom(live, addon)?.remote_access,
      (addon) => (a ? displayNameOn(a, addon) : null))
    : []
  // A compact row names the open problems each add-on's live details list. While they are asked,
  // and once the read failed, it reads as without them: they may have closed since.
  const named = !open && asked && live.data && live.error === null
    ? addons.flatMap((addon) => {
      const details = live.data?.find((d) => d.addon === addon)?.details
      return details?.problems?.length ? [{ addon, details }] : []
    })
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
          {a && <AssetStateWord asset={a} named />}
          <p className="ticket-asset-sub">
            {sub}
            {!open && why && <> · {addonName(why.addon, why.addon_display_name)}{summary && <>: {summary}</>}</>}
          </p>
          {named.length > 0 && (
            <div className="ticket-asset-problems">
              {named.map(({ addon, details }) => (
                <div key={addon}>
                  {/* The add-on the line above names needs no name again, unless another lists some too. */}
                  {(named.length > 1 || addon !== why?.addon) && <strong>{addonName(addon, a ? displayNameOn(a, addon) : null)}</strong>}
                  <LiveProblems details={details} brief />
                </div>
              ))}
            </div>
          )}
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
              <strong>{addonName(why.addon, why.addon_display_name)}</strong>{summary && <>: {summary}</>}
            </p>
          )}
          <RemoteAccessProblem opener={opener} />
          {asked && <Problem error={live.error} />}
          {a?.retired_at && <p className="hint">{t('asset.retiredHint')}</p>}
          {a && addons.length === 0 && <p className="hint">{t('asset.noAddons')}</p>}
          {notAsked && <p className="hint">{t('asset.notAsked')}</p>}
          {a && asked && !notAsked && (
            <div className="ticket-asset-addons">
              {addons.map((addon) => (
                <AddonPanel key={addon} asset={a} addon={addon} details={detailsFrom(live, addon)} level={3}
                  ticketNumber={ticketNumber} onAttempted={() => void onChanged()} onSignedOut={onSignedOut} />
              ))}
            </div>
          )}
          <AssetTickets assetId={linked.id} tickets={tickets} level={3}
            title={t('ticketAssets.otherTickets')} empty={t('ticketAssets.noOtherTickets')} />
        </div>
      )}
    </section>
  )
}
