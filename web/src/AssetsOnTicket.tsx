// A ticket's assets, in its context, so that what the computer the requester writes about says now
// is beside the conversation. Those with a problem come first, then those with a warning. Each is a
// card: its kind's icon, name and asset state, where it is and who holds it, a line per add-on with
// its state, its summary, the names of its first open problems and its measures, and the remote
// access views; the rest its add-ons say and the asset's other tickets open on a click. The asset
// states and summaries come from the add-ons' reads of all their assets at once (ADR 0015), through
// the asset list narrowed to the ticket; the live details of all the ticket's assets come in one
// read of the ticket's; an asset with its details open asks for its other tickets besides. Under
// them an agent whose role allows it links another, and each card unlinks its own.
import { useCallback, useId, useRef, useState, type FormEvent } from 'react'
import {
  getTicketAssetLiveDetails,
  linkTicketAsset,
  listAssets,
  listCustomerAssets,
  unlinkTicketAsset,
  type Asset,
  type AssetLiveDetails,
  type AssetWithState,
  type OwnRefresh,
  type TicketDetail,
} from './api/client'
import { addonName, addonSays, detailsFrom, displayNameOn } from './addon'
import { AddonPanel } from './AddonPanel'
import { AddonSaying, AssetStateWord } from './AssetStateWord'
import { AssetTickets } from './AssetTickets'
import { Card } from './Card'
import { useI18n } from './i18n/context'
import { KindIcon } from './KindIcon'
import { LiveProblems, LiveValues } from './LiveDetails'
import { HeadRemoteAccess, RemoteAccessProblem } from './RemoteAccess'
import { requesterLabel } from './people'
import { Problem } from './Problem'
import { addonsOf, offersByView } from './remoteViews'
import { assetHref } from './route'
import { useSession } from './session'
import { Tag } from './Tag'
import { ticketsOfAsset } from './ticketsOfAsset'
import { useAction, useLoad } from './useAction'
import { useNow } from './useNow'
import { usePoll } from './usePoll'
import { useRemoteAccess, type RemoteAccessOpener } from './useRemoteAccess'

/**
 * Asset states change over minutes, and each refresh asks the add-ons for the live details of the
 * ticket's assets again: as the asset's page and the asset list, not more often.
 */
const refreshMs = 60_000

/** How many of the asset's other tickets its details show. */
const otherTicketsShown = 5

/** How far up an asset comes: a problem, then a warning, then the others in the ticket's order. */
const rank = (a: AssetWithState | null) => (a?.state === 'problem' ? 0 : a?.state === 'warning' ? 1 : 2)

/**
 * An asset's add-ons are asked about it while it is active and an add-on supplies it or is linked to
 * it, as on its page.
 */
const asksAddons = (a: AssetWithState | null): a is AssetWithState => a !== null && !a.retired_at && addonsOf(a).length > 0

/** What an add-on says of an asset now: undefined while it is asked, null when it did not say. */
type Details = AssetLiveDetails['details'] | undefined

interface Props {
  ticket: TicketDetail
  /** After a link changed; `part` takes the keyboard when what was pressed went away. */
  onChanged: (part?: HTMLElement | null) => Promise<void>
  /** After a remote access attempt from the ticket, which its conversation records. */
  onAttempted: () => Promise<void>
  onSignedOut: () => void
}

/** Nothing at all for a ticket that links no asset, where none can be linked either. */
export function AssetsOnTicket({ ticket, onChanged, onAttempted, onSignedOut }: Props) {
  const { t } = useI18n()
  // Changing the links is working the ticket; those of a closed ticket do not change.
  const canWork = useSession().can('tickets.work')
  const locked = ticket.state === 'closed' || !canWork
  const action = useAction(onSignedOut)
  const section = useRef<HTMLElement>(null)
  const linked = ticket.assets.length > 0
  if (!linked && locked) return null

  function unlink(assetId: string) {
    void action.run(() => unlinkTicketAsset(ticket.number, assetId)).then(() => onChanged(section.current))
  }

  return (
    <section className="context-part" aria-label={t('ticketAssets.label')} ref={section} tabIndex={-1}>
      <h2>{t('links.assets')}</h2>
      {!linked && <p className="empty">{t('ticketAssets.none')}</p>}
      {linked && (
        <LinkedAssets ticket={ticket} unlinking={action.busy} onUnlink={locked ? null : unlink}
          onAttempted={onAttempted} onSignedOut={onSignedOut} />
      )}
      <Problem error={action.error} />
      {!locked && <LinkAsset ticket={ticket} onChanged={onChanged} onSignedOut={onSignedOut} />}
    </section>
  )
}

/** Links one more of the customer's assets, which are read once the agent asks to. */
function LinkAsset({ ticket, onChanged, onSignedOut }: Omit<Props, 'onAttempted'>) {
  const { t } = useI18n()
  const [open, setOpen] = useState(false)
  const customerId = ticket.customer.id
  // Read again when the ticket moves to another customer.
  const load = useCallback(
    (): Promise<Asset[]> => (open ? listCustomerAssets(customerId) : Promise.resolve([])), [open, customerId])
  const options = useLoad(load, onSignedOut)
  const action = useAction(onSignedOut)
  const [chosen, setChosen] = useState('')
  const summary = useRef<HTMLElement>(null)
  // Retired assets get no new links.
  const candidates = options.data?.filter((a) => !a.retired_at && !ticket.assets.some((l) => l.id === a.id)) ?? []

  function link(event: FormEvent) {
    event.preventDefault()
    if (!chosen) return
    void action.run(() => linkTicketAsset(ticket.number, chosen)).then(async (ok) => {
      if (ok) {
        setChosen('')
        // Its button cannot be pressed until another is chosen, nor the choice open with none left.
        summary.current?.focus()
      }
      await onChanged()
    })
  }

  return (
    // The browser opens and closes it, and what it reads follows.
    <details className="link-more" onToggle={(e) => setOpen(e.currentTarget.open)}>
      <summary ref={summary}>{t('ticketAssets.link')}</summary>
      <form className="inline-form" onSubmit={link}>
        <label>
          {t('links.addAsset', { customer: ticket.customer.name })}
          <select value={chosen} disabled={!options.data || candidates.length === 0}
            onChange={(e) => setChosen(e.target.value)}>
            <option value="">
              {!options.data ? t('links.loading')
                : candidates.length === 0 ? t('links.noAssetLeft') : t('asset.choose')}
            </option>
            {candidates.map((a) => <option key={a.id} value={a.id}>{a.name} ({a.kind})</option>)}
          </select>
        </label>
        <button type="submit" disabled={action.busy || !chosen}>{t('action.link')}</button>
      </form>
      <Problem error={options.error ?? action.error} />
    </details>
  )
}

function LinkedAssets({ ticket, unlinking, onUnlink, onAttempted, onSignedOut }: Omit<Props, 'onChanged'> & {
  unlinking: boolean
  /** Null where the links do not change. */
  onUnlink: ((assetId: string) => void) | null
}) {
  const number = ticket.number
  // Asked again when the ticket links other assets, rather than each time the ticket is reloaded.
  const linked = ticket.assets.map((a) => a.id).join(' ')
  const load = useCallback(
    (ownRefresh: OwnRefresh) => (linked
      ? listAssets({ ticket: String(number), include_retired: 'true' }, ownRefresh)
      : Promise.resolve([])),
    [number, linked])
  const states = useLoad(load, onSignedOut)
  // The live details of all the ticket's assets in one read, rather than one per asset. When their
  // answer came is kept, for its times to be counted from.
  const [answeredAt, setAnsweredAt] = useState(0)
  const loadLive = useCallback(
    (ownRefresh: OwnRefresh) => (linked
      ? getTicketAssetLiveDetails(number, ownRefresh).then((details) => {
        setAnsweredAt(Date.now())
        return details
      })
      : Promise.resolve([])),
    [number, linked])
  const live = useLoad(loadLive, onSignedOut)
  const now = useNow(answeredAt)
  usePoll((ownRefresh) => Promise.all([states.reload(ownRefresh), live.reload(ownRefresh)]), refreshMs)
  // The last answers stay while the assets are asked again after a link changed, so that the cards
  // do not go back to being asked meanwhile; an asset just linked shows by its name and kind until
  // it comes. Live details do not stay once they failed to be read again: what they said may be over.
  const [last, setLast] = useState<AssetWithState[] | null>(null)
  if (states.data && states.data !== last) setLast(states.data)
  const known = states.data ?? last
  const [lastLive, setLastLive] = useState<{ linked: string; data: AssetLiveDetails[] } | null>(null)
  if (live.error !== null) {
    if (lastLive) setLastLive(null)
  } else if (live.data && live.data !== lastLive?.data) setLastLive({ linked, data: live.data })
  const liveOf = (id: string) => {
    const read = live.data ?? (lastLive?.linked.split(' ').includes(id) ? lastLive.data : null)
    return { data: read && read.filter((d) => d.asset_id === id), error: live.error }
  }

  // A stable sort: within each rank the ticket's own order.
  const rows = ticket.assets
    .map((l) => ({ linked: l, asset: known?.find((a) => a.id === l.id) ?? null }))
    .sort((x, y) => rank(x.asset) - rank(y.asset))

  return (
    <div className="context-assets" aria-busy={states.data === null && states.error === null}>
      <Problem error={states.error} />
      {/* Once for all the cards, each of whose lines says that its live details are missing. */}
      {rows.some((r) => asksAddons(r.asset)) && <Problem error={live.error} />}
      {rows.map(({ linked: l, asset }) => (
        <TicketAsset key={l.id} linked={l} asset={asset} live={liveOf(l.id)} now={now}
          ticketNumber={number} unlinking={unlinking} onUnlink={onUnlink} onAttempted={onAttempted} onSignedOut={onSignedOut} />
      ))}
    </div>
  )
}

/** The card of one of the ticket's assets. */
function TicketAsset({ linked, asset: a, live, now, ticketNumber, unlinking, onUnlink, onAttempted, onSignedOut }: {
  linked: TicketDetail['assets'][number]
  /** What the asset list says of it; null until it comes, or when it could not be read. */
  asset: AssetWithState | null
  /** Its live details, one entry per add-on asked, from the ticket's read of all its assets'. */
  live: { data: AssetLiveDetails[] | null; error: unknown }
  /** What "16 minutes ago" is counted from. */
  now: number
  ticketNumber: number
  unlinking: boolean
  onUnlink: ((assetId: string) => void) | null
  onAttempted: () => Promise<void>
  onSignedOut: () => void
}) {
  const { t } = useI18n()
  const { can } = useSession()
  const id = useId()
  const [open, setOpen] = useState(false)
  const addons = a ? addonsOf(a) : []
  // The core answers nothing at all when it asks none of the add-ons, as for an offboarded
  // customer's assets.
  const asks = asksAddons(a)
  const notAsked = asks && live.data?.length === 0
  const asked = asks && !notAsked
  // Once the read failed the card says what it did without it: a problem the live details named, or
  // a disk they showed full, may be over since.
  const detailsOf = (addon: string): Details => (live.error === null ? detailsFrom(live, addon) : null)
  const opener = useRemoteAccess(onSignedOut)
  const offers = asked && can('assets.remote_control')
    ? offersByView(addons, (addon) => detailsFrom(live, addon)?.remote_access, (addon) => displayNameOn(a, addon))
    : []
  // Opened from the ticket, whose conversation records the attempt, opened or refused.
  const fromTicket: RemoteAccessOpener = {
    ...opener,
    open: (assetId, addon, view) => opener.open(assetId, addon, view, ticketNumber).finally(() => void onAttempted()),
  }
  const name = a?.name ?? linked.name

  return (
    <Card label={name} className="context-asset">
      <div className="context-asset-head">
        {/* Left out for screen readers: the kind is in words under the name. */}
        {a && <span aria-hidden="true"><KindIcon icon={a.kind_icon} name={a.kind} /></span>}
        <h3><a href={assetHref(linked.id)}>{name}</a></h3>
        {a && <AssetStateWord asset={a} named />}
        <p>
          {[
            a?.kind ?? linked.kind,
            a?.at_site?.name,
            a?.holder && t('ticketAssets.heldBy', { holder: requesterLabel(t, a.holder.name, a.holder.address) }),
          ].filter(Boolean).join(', ')}
        </p>
      </div>
      {a?.retired_at && <p className="hint">{t('asset.retiredHint')}</p>}
      {notAsked && <p className="hint">{t('asset.notAsked')}</p>}
      {asked && (
        <ul className="addon-lines">
          {addons.map((addon) => <AddonLine key={addon} asset={a} addon={addon} details={detailsOf(addon)} now={now} />)}
        </ul>
      )}
      {offers.length > 0 && <HeadRemoteAccess assetId={linked.id} offers={offers} opener={fromTicket} />}
      <RemoteAccessProblem opener={opener} />
      {/* The button that opens the details stays where it is, and keeps the focus. */}
      <div className="context-asset-actions">
        <button type="button" className="link" aria-expanded={open} aria-controls={open ? `${id}-details` : undefined}
          aria-label={t(open ? 'ticketAssets.hideDetailsOf' : 'ticketAssets.showDetailsOf', { name })}
          onClick={() => setOpen(!open)}>
          {open ? t('ticketAssets.hideDetails') : t('ticketAssets.showDetails')}
        </button>
        {onUnlink && (
          <button type="button" className="link danger" disabled={unlinking}
            aria-label={t('links.unlinkNamed', { name })} onClick={() => onUnlink(linked.id)}>
            {t('action.unlink')}
          </button>
        )}
      </div>
      {open && (
        <div id={`${id}-details`} className="context-asset-details">
          {a && addons.length === 0 && <p className="hint">{t('asset.noAddons')}</p>}
          {asked && addons.map((addon) => (
            <AddonPanel key={addon} asset={a} addon={addon} details={detailsOf(addon)} onTicket
              now={now} onSignedOut={onSignedOut} />
          ))}
          <OtherTickets assetId={linked.id} ticketNumber={ticketNumber} onSignedOut={onSignedOut} />
        </div>
      )}
    </Card>
  )
}

/** What one add-on says of the asset: its state and why, the names of its first open problems, its measures. */
function AddonLine({ asset: a, addon, details, now }: {
  asset: AssetWithState
  addon: string
  details: Details
  now: number
}) {
  const { t } = useI18n()
  const name = addonName(addon, displayNameOn(a, addon))
  const says = addonSays(a.state_by_addon.find((e) => e.addon === addon), details)
  return (
    <li>
      <strong>{name}</strong>{' '}
      {says.state && <AddonSaying state={says.state} summary={says.summary} />}
      {says.answer === 'asked' && <> <span className="muted">{t('liveDetails.asking', { addon: name })}</span></>}
      {says.answer === 'none' && <> <Tag tone="ended">{t('asset.unavailable')}</Tag></>}
      {details && <LiveProblems details={details} brief />}
      {details && <LiveValues details={details} part="measures" now={now} />}
    </li>
  )
}

/** The other tickets that refer to the asset, read while its details are open. */
function OtherTickets({ assetId, ticketNumber, onSignedOut }: {
  assetId: string
  ticketNumber: number
  onSignedOut: () => void
}) {
  const { t } = useI18n()
  const load = useCallback(
    (ownRefresh: OwnRefresh) => ticketsOfAsset(assetId, ownRefresh)
      .then((tickets) => tickets.filter((other) => other.number !== ticketNumber).slice(0, otherTicketsShown)),
    [assetId, ticketNumber])
  const tickets = useLoad(load, onSignedOut)
  usePoll(tickets.reload, refreshMs)
  return (
    <AssetTickets assetId={assetId} tickets={tickets} onTicket
      title={t('ticketAssets.otherTickets')} empty={t('ticketAssets.noOtherTickets')} />
  )
}
