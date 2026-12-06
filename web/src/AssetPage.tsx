// An asset's page: its asset state and why, what each of its add-ons says of it now, its tickets
// and remote sessions, its data and where it comes from, its link proposals, and what the agent's
// role allows on it: remote access, opening a ticket on it, and editing or retiring it as its
// customer's assets are edited (only the holder of one an add-on supplies, which retires it itself).
// A retired asset keeps its page, read-only: its add-ons are not asked about it, it offers no remote
// access, and no ticket can link it; neither is an offboarded customer's asset changed or given
// tickets.
import { useCallback, useEffect, useId, useLayoutEffect, useRef, useState, type FormEvent, type Ref } from 'react'
import {
  getAsset,
  getAssetLiveDetails,
  getCustomer,
  listAssetKinds,
  listAssetLinkProposals,
  Refused,
  retireAsset,
  updateAsset,
  type AssetLiveDetails,
  type AssetWithState,
  type CustomerDetail,
  type OwnRefresh,
  type RemoteAccessView,
} from './api/client'
import { addonName, detailsFrom, inLanguage, whyOf } from './addon'
import { AssetRemoteSessions } from './AssetRemoteSessions'
import { AssetTickets } from './AssetTickets'
import { draftOf, type Draft } from './assetDraft'
import { DecidedLinkProposals, WhereItIs } from './Assets'
import { useI18n } from './i18n/context'
import { KindIcon } from './KindIcon'
import { RemoteAccess, RemoteAccessProblem } from './LiveDetails'
import { NewTicketOnAsset } from './NewTicket'
import { PageHead } from './PageHead'
import { requesterLabel } from './people'
import { Problem } from './Problem'
import { addonsOf, offersByView, type Offer, type ViewOffers } from './remoteViews'
import { assetsHref, customerHref, requesterHref } from './route'
import { useSession } from './session'
import { ticketsOfAsset } from './ticketsOfAsset'
import { useAction, useLoad } from './useAction'
import { usePoll } from './usePoll'
import { useAssetRemoteSessions } from './useAssetRemoteSessions'
import { useRemoteAccess, type RemoteAccessOpener } from './useRemoteAccess'

/**
 * The page asks again every minute: an asset's state changes over minutes, and each refresh asks
 * its add-ons for their live details again, so not more often.
 */
const refreshMs = 60_000

/**
 * An unknown asset and one of a customer outside the agent's customer access read the same; so
 * does an address whose id is not one at all, which the core refuses as a bad request.
 */
const notFound = (error: unknown) => error instanceof Refused && (error.status === 404 || error.status === 400)

const none = <span className="muted">—</span>

export function AssetPage({ id, onSignedOut }: { id: string; onSignedOut: () => void }) {
  const { t } = useI18n()
  const { can } = useSession()
  const load = useCallback((ownRefresh: OwnRefresh) => getAsset(id, ownRefresh), [id])
  const asset = useLoad(load, onSignedOut)
  const a = asset.data
  const active = a !== null && !a.retired_at
  // Its add-ons are asked about it while it is active and an add-on supplies it or is linked to it.
  const asks = active && (Boolean(a.source_addon) || a.linked_addons.length > 0)
  const asking = useRef(asks)
  useLayoutEffect(() => {
    asking.current = asks
  })
  // Asked apart, so that the asset shows at once and what its add-ons say when they have answered;
  // null when they are not asked.
  const loadLive = useCallback(
    (ownRefresh: OwnRefresh) => (asking.current ? getAssetLiveDetails(id, ownRefresh) : Promise.resolve(null)),
    [id])
  const live = useLoad(loadLive, onSignedOut)
  const opener = useRemoteAccess(onSignedOut)
  const sessions = useAssetRemoteSessions(id, onSignedOut)
  const loadTickets = useCallback((ownRefresh: OwnRefresh) => ticketsOfAsset(id, ownRefresh), [id])
  const tickets = useLoad(loadTickets, onSignedOut)
  const [refreshing, setRefreshing] = useState(false)
  const [openingTicket, setOpeningTicket] = useState(false)
  const openTicketButton = useRef<HTMLButtonElement>(null)
  // The new ticket form, closed by Cancel, gives the focus back to the button that opened it,
  // rather than leaving it nowhere once the form is gone.
  const wasOpeningTicket = useRef(false)
  useEffect(() => {
    if (wasOpeningTicket.current && !openingTicket) openTicketButton.current?.focus()
    wasOpeningTicket.current = openingTicket
  }, [openingTicket])
  const manages = can('catalog.manage')
  const opensTickets = can('tickets.open')
  const customerId = a?.customer_id ?? null
  // Its customer's sites and requesters to choose from, and whether it is offboarded: read only
  // for an agent whose role lets them change the asset or open a ticket on it.
  const loadCustomer = useCallback(
    (ownRefresh: OwnRefresh) => (customerId && (manages || opensTickets)
      ? getCustomer(customerId, ownRefresh)
      : Promise.resolve(null)),
    [customerId, manages, opensTickets])
  const customer = useLoad(loadCustomer, onSignedOut)
  // The customer's open link proposals, of which those on this asset are shown, to every agent.
  const loadProposals = useCallback(
    (ownRefresh: OwnRefresh) => (customerId ? listAssetLinkProposals(customerId, ownRefresh) : Promise.resolve(null)),
    [customerId])
  const proposals = useLoad(loadProposals, onSignedOut)

  const { reload: reloadAsset } = asset
  const { reload: reloadLive } = live
  const { reload: reloadSessions } = sessions
  const { reload: reloadTickets } = tickets
  const { reload: reloadCustomer } = customer
  const { reload: reloadProposals } = proposals
  // Whether the latest refresh was the UI's own, on its timer: a read of the live details that the
  // asset it brought sets off is the UI's own too, not the agent's activity (ADR 0013).
  const ownLatest = useRef<OwnRefresh>(false)
  const refresh = useCallback((ownRefresh: OwnRefresh) => {
    ownLatest.current = ownRefresh
    return Promise.all([
      reloadAsset(ownRefresh), reloadLive(ownRefresh), reloadSessions(ownRefresh), reloadTickets(ownRefresh),
      reloadCustomer(ownRefresh), reloadProposals(ownRefresh),
    ])
  }, [reloadAsset, reloadLive, reloadSessions, reloadTickets, reloadCustomer, reloadProposals])
  usePoll(refresh, refreshMs)
  // Once the asset is there, and whenever it comes to be asked about.
  useEffect(() => {
    if (asks) void reloadLive(ownLatest.current)
  }, [asks, reloadLive])

  async function refreshNow() {
    setRefreshing(true)
    try {
      await refresh(false)
    } finally {
      setRefreshing(false)
    }
  }

  // Also when the asset was shown before: its customer may have left the agent's access since.
  if (notFound(asset.error)) {
    return (
      <div className="page">
        <PageHead back={{ href: assetsHref(), label: t('asset.back') }} title={t('asset.notFound')} />
        <p className="notice">{t('asset.notFoundHint')}</p>
      </div>
    )
  }
  if (!a) {
    return (
      <div className="page">
        <PageHead back={{ href: assetsHref(), label: t('asset.back') }} />
        <Problem error={asset.error} />
      </div>
    )
  }

  // Its source first, then the add-ons linked to it, which come by name.
  const addons = addonsOf(a)
  // What each add-on says now: undefined while it is asked, null when it did not say. The core
  // answers nothing at all when it asks none of them, as for an offboarded customer's assets.
  const notAsked = asks && live.data?.length === 0
  const detailsOf = (addon: string) => detailsFrom(live, addon)
  const offers = active && can('assets.remote_control')
    ? offersByView(addons, (addon) => detailsOf(addon)?.remote_access)
    : []
  // An attempt is recorded whether it opens or is refused: the list shows it at once.
  const headOpener: RemoteAccessOpener = {
    ...opener,
    open: (...attempt) => opener.open(...attempt).finally(() => void reloadSessions()),
  }
  // Left out for screen readers: the kind is in words beside the name.
  const kindIcon = <span aria-hidden="true"><KindIcon icon={a.kind_icon} name={a.kind} /></span>
  // An asset is changed, and a ticket opened on it, only while it is active and its customer is not
  // offboarded, as the core asks: known once its customer has been read.
  const c = customer.data
  const changeable = active && c !== null && !c.offboarded_at
  const opensTicket = opensTickets && changeable

  return (
    <>
      <PageHead
        back={[{ href: assetsHref(), label: t('desk.assets') }, { href: customerHref(a.customer_id), label: a.customer_name }]}
        title={<>{kindIcon}{a.name}</>}
        line={a.kind}
        actions={<>
          {offers.length > 0 && <HeadRemoteAccess assetId={a.id} offers={offers} opener={headOpener} />}
          <button type="button" disabled={refreshing} onClick={() => void refreshNow()}>{t('asset.refresh')}</button>
        </>}
      />
      <div className="asset-page">
        <RemoteAccessProblem opener={opener} />
        <Problem error={asset.error} />
        <Problem error={live.error} />
        <Problem error={customer.error} />
        <StateBand asset={a} notAsked={notAsked} openTicketRef={openTicketButton}
          onOpenTicket={opensTicket && !openingTicket ? () => setOpeningTicket(true) : null} />
        {opensTicket && openingTicket && (
          <NewTicketOnAsset
            asset={{
              id: a.id,
              name: a.name,
              customerId: a.customer_id,
              customerName: a.customer_name,
              holderAddress: a.holder?.address ?? null,
            }}
            onCancel={() => setOpeningTicket(false)} onSignedOut={onSignedOut} />
        )}
        <div className="asset-main">
          {asks && !notAsked && addons.map((addon) => (
            <AddonPanel key={addon} asset={a} addon={addon} details={detailsOf(addon)}
              onAttempted={() => void reloadSessions()} onSignedOut={onSignedOut} />
          ))}
          <AssetTickets assetId={a.id} tickets={tickets} />
          <AssetRemoteSessions list={sessions} />
        </div>
        <div className="asset-side">
          <AssetData asset={a} editWith={manages && changeable ? c : null} onChanged={reloadAsset}
            onSignedOut={onSignedOut} />
          <WhereItComesFrom asset={a} />
          <Problem error={proposals.error} />
          {/* Every agent sees them; those who manage the catalog act on them, as on the customer's
              page, unless the customer is offboarded. Not on a retired asset's page, which only
              reads: the core links an add-on to no retired asset, and the proposal is discarded
              among the customer's. */}
          {/* Accepting links the add-on to the asset: it then says where the asset comes from, and
              what that add-on says of it now. */}
          <DecidedLinkProposals proposals={proposals.data?.filter((p) => p.asset_id === a.id) ?? []}
            readOnly={!manages || !changeable}
            onAccepted={() => Promise.all([reloadProposals(), reloadAsset(), reloadLive()])}
            onDiscarded={reloadProposals} onSignedOut={onSignedOut} />
        </div>
      </div>
    </>
  )
}

/**
 * Desktop, Terminal and Files at the top of the page: a button opens the view through the one
 * add-on that offers it; when several do, it opens a small menu naming them, so that the agent can
 * fall back on another when one does not work.
 */
export function HeadRemoteAccess({ assetId, offers, opener }: {
  assetId: string
  offers: ViewOffers[]
  opener: RemoteAccessOpener
}) {
  const { t } = useI18n()
  const offline = offers.every((v) => v.offers.every((o) => !o.online))
  return (
    <div className="head-remote-access" role="group" aria-label={t('asset.remoteAccess')}>
      {offers.map(({ view, offers: through }) => through.length === 1 ? (
        <button key={view} type="button" disabled={!through[0].online || opener.busy}
          onClick={() => void opener.open(assetId, through[0].addon, view)}>
          {t(`remoteAccess.${view}`)}
        </button>
      ) : (
        <ViewMenu key={view} view={view} offers={through} busy={opener.busy}
          onChoose={(addon) => void opener.open(assetId, addon, view)} />
      ))}
      {offline && <span className="marker unavailable">{t('remoteAccess.offline')}</span>}
    </div>
  )
}

/**
 * A view several add-ons offer: its button shows the add-ons to open it through. It closes on a
 * choice and on Escape, the focus going back to its button, on a click elsewhere and when the focus
 * leaves it.
 */
function ViewMenu({ view, offers, busy, onChoose }: {
  view: RemoteAccessView
  offers: Offer[]
  busy: boolean
  onChoose: (addon: string) => void
}) {
  const { t } = useI18n()
  const [open, setOpen] = useState(false)
  const wrapper = useRef<HTMLDivElement>(null)
  const button = useRef<HTMLButtonElement>(null)
  const id = useId()

  useEffect(() => {
    if (!open) return
    const outside = (e: MouseEvent) => {
      if (!wrapper.current?.contains(e.target as Node)) setOpen(false)
    }
    const escape = (e: KeyboardEvent) => {
      if (e.key !== 'Escape') return
      setOpen(false)
      button.current?.focus()
    }
    document.addEventListener('mousedown', outside)
    document.addEventListener('keydown', escape)
    return () => {
      document.removeEventListener('mousedown', outside)
      document.removeEventListener('keydown', escape)
    }
  }, [open])

  return (
    <div className="view-menu" ref={wrapper}
      onBlur={(e) => {
        // A click on an item that cannot be chosen (through an add-on that cannot reach the asset)
        // moves the focus nowhere, and the menu stays; a click elsewhere closes it above.
        const next = e.relatedTarget
        if (next && !wrapper.current?.contains(next)) setOpen(false)
      }}>
      <button ref={button} type="button" aria-expanded={open} aria-controls={open ? id : undefined}
        aria-label={t('asset.viewThrough', { view: t(`remoteAccess.${view}`) })}
        onClick={() => setOpen(!open)}>
        {t(`remoteAccess.${view}`)} <span aria-hidden="true">▾</span>
      </button>
      {open && (
        <ul id={id} className="view-menu-list">
          {offers.map((o) => (
            <li key={o.addon}>
              <button type="button" disabled={!o.online || busy}
                onClick={() => { setOpen(false); button.current?.focus(); onChoose(o.addon) }}>
                {t('asset.through', { addon: addonName(o.addon) })}
                {!o.online && <span className="muted"> · {t('remoteAccess.offline')}</span>}
              </button>
            </li>
          ))}
        </ul>
      )}
    </div>
  )
}

/**
 * The asset state and why: the worst its add-ons give it in their reads of all their assets at
 * once, with what the first add-on giving that problem or warning says. A retired asset has its
 * date instead, an asset no add-on supplies or is linked to none. Beside it, "Open a ticket" for
 * the agents who may open one on the asset.
 */
function StateBand({ asset: a, notAsked, onOpenTicket, openTicketRef }: {
  asset: AssetWithState
  /** Its add-ons are not asked about it, as the core asks none about an offboarded customer's assets. */
  notAsked: boolean
  /** Shows the form of a new ticket on the asset; null when it is not offered. */
  onOpenTicket: (() => void) | null
  openTicketRef: Ref<HTMLButtonElement>
}) {
  const { t, locale, formatTime } = useI18n()
  if (a.retired_at) {
    return (
      <div className="state-band state-retired">
        <p className="state-why"><strong>{t('asset.retiredOn', { date: formatTime(a.retired_at) })}</strong></p>
        <p className="hint">{t('asset.retiredHint')}</p>
      </div>
    )
  }
  const state = a.state ?? null
  const why = whyOf(a)
  const summary = why?.summary ? inLanguage(why.summary, locale) : null
  const withAddons = Boolean(a.source_addon) || a.linked_addons.length > 0
  return (
    <div className={`state-band state-${state ?? 'none'}`}>
      <p className="state-why">
        <span className="visually-hidden">{t('asset.stateLabel')} </span>
        <span className={`asset-state state-${state ?? 'none'}`}>{state ? t(`assetState.${state}`) : t('asset.noState')}</span>
        {why && <span>{addonName(why.addon)}{summary && <>: {summary}</>}</span>}
      </p>
      {!state && (
        <p className="hint">
          {!withAddons ? t('asset.noAddons') : notAsked ? t('asset.notAsked') : t('asset.noStateRead')}
        </p>
      )}
      {onOpenTicket && (
        <button ref={openTicketRef} type="button" className="band-action" onClick={onOpenTicket}>
          {t('asset.openTicket')}
        </button>
      )}
    </div>
  )
}

/**
 * What one add-on says of the asset now, as its live details: its state, every value and link it
 * gives, and the views of remote access it offers to the agents whose role allows it.
 */
export function AddonPanel({ asset: a, addon, details, ticketNumber, level = 2, onAttempted, onSignedOut }: {
  asset: AssetWithState
  addon: string
  /** Undefined while it is asked; null when it did not answer in time, or could not. */
  details: AssetLiveDetails['details'] | undefined
  /** The ticket remote access is opened from, when the panel is on one. */
  ticketNumber?: number
  /** Its title's heading level: 3 under the asset's own heading on a ticket. */
  level?: 2 | 3
  /** A view was asked of the add-on, whether it opened or was refused: both are recorded. */
  onAttempted: () => void
  onSignedOut: () => void
}) {
  const { t, locale } = useI18n()
  const { can } = useSession()
  const id = useId()
  const name = addonName(addon)
  const Heading = level === 3 ? 'h3' : 'h2'
  return (
    <section className="panel addon-panel" aria-labelledby={`${id}-title`}>
      <div className="addon-head">
        <Heading id={`${id}-title`}>{name}</Heading>
        <span className="marker">{addon === a.source_addon ? t('asset.source') : t('asset.linked')}</span>
        {details === undefined ? (
          <span className="muted">{t('liveDetails.asking', { addon: name })}</span>
        ) : details === null ? (
          <span className="marker unavailable">{t('asset.unavailable')}</span>
        ) : (
          <span className={`marker live-${details.state}`}>{t(`liveDetails.${details.state}`)}</span>
        )}
      </div>
      {details === null && <p className="hint">{t('asset.unavailableHint')}</p>}
      {details && details.fields.length > 0 && (
        <dl className="label-values">
          {details.fields.map((f, i) => (
            <div key={i}>
              <dt>{inLanguage(f.label, locale)}</dt>
              <dd>{f.value}</dd>
            </div>
          ))}
        </dl>
      )}
      {details && details.links.length > 0 && (
        <ul className="items">
          {details.links.map((l, i) => (
            <li key={i}>
              <a href={l.url} target="_blank" rel="noopener noreferrer">{inLanguage(l.label, locale)}</a>
            </li>
          ))}
        </ul>
      )}
      {details?.remote_access && can('assets.remote_control') && (
        <RemoteAccess assetId={a.id} addon={addon} offered={details.remote_access} ticketNumber={ticketNumber}
          onAttempted={onAttempted} onSignedOut={onSignedOut} />
      )}
    </section>
  )
}

/**
 * The asset's own data: its kind, customer, where it is, holder, serial number and hardware UUID.
 * Those who manage the catalog edit it in place, as in the customer's assets: an asset entered by
 * hand its kind, name, serial number, own site and holder; one an add-on supplies only its holder,
 * its source changing the rest. They retire an asset entered by hand; its source retires the other.
 */
function AssetData({ asset: a, editWith, onChanged, onSignedOut }: {
  asset: AssetWithState
  /** Its customer, when the agent may change the asset: the sites and requesters to choose from. */
  editWith: CustomerDetail | null
  onChanged: () => Promise<void>
  onSignedOut: () => void
}) {
  const { t } = useI18n()
  const id = useId()
  const action = useAction(onSignedOut)
  const [editing, setEditing] = useState<Draft | null>(null)
  // Editing ends when the asset can no longer be changed, as once retired by another agent, with
  // the draft and its refusal: they do not come back if it can be changed again.
  const draft = editWith ? editing : null
  const mayEdit = editWith !== null
  const [mayEditBefore, setMayEditBefore] = useState(mayEdit)
  if (mayEdit !== mayEditBefore) {
    setMayEditBefore(mayEdit)
    if (!mayEdit) {
      setEditing(null)
      action.clear()
    }
  }
  // Once the form is gone, by Cancel or Save, the focus goes back to Edit rather than nowhere.
  const editButton = useRef<HTMLButtonElement>(null)
  const wasEditing = useRef(false)
  useEffect(() => {
    if (wasEditing.current && !draft) editButton.current?.focus()
    wasEditing.current = draft !== null
  }, [draft])
  // The kinds to choose from, once an asset entered by hand is being edited.
  const needsKinds = draft !== null && !draft.source
  const loadKindsWhenNeeded = useCallback(() => (needsKinds ? listAssetKinds() : Promise.resolve(null)), [needsKinds])
  const kinds = useLoad(loadKindsWhenNeeded, onSignedOut)

  function save(event: FormEvent) {
    event.preventDefault()
    if (!draft || !draft.kindId || !draft.name.trim()) return
    // What its source supplied is sent as the page shows it now, not as it was when editing began,
    // so that the add-on changing it meanwhile does not have the holder refused.
    const fields = draft.source
      ? {
          kind_id: a.kind_id,
          name: a.name,
          serial_number: a.serial_number ?? null,
          site_id: a.site?.id ?? null,
          holder_id: draft.holderId || null,
        }
      : {
          kind_id: draft.kindId,
          name: draft.name.trim(),
          serial_number: draft.serialNumber.trim() || null,
          site_id: draft.siteId || null,
          holder_id: draft.holderId || null,
        }
    void action.run(() => updateAsset(draft.id, fields)).then(async (ok) => {
      if (!ok) return
      setEditing(null)
      await onChanged()
    })
  }

  function retire() {
    const question = a.holder
      ? t('assets.confirmRetireHeld', { name: a.name, holder: requesterLabel(t, a.holder.name, a.holder.address) })
      : t('assets.confirmRetire', { name: a.name })
    if (!window.confirm(question)) return
    void action.run(() => retireAsset(a.id)).then(async (ok) => { if (ok) await onChanged() })
  }

  if (draft && editWith) {
    // An asset is put only at an active site, and given only to a requester who has not departed.
    const sites = editWith.sites.filter((s) => !s.retired_at)
    const holders = editWith.requester_list.filter((r) => !r.departed)
    const field = (name: string) => `${id}-${name}`
    return (
      <section className="panel" aria-labelledby={`${id}-title`}>
        <h2 id={`${id}-title`}>{t('asset.data')}</h2>
        <form className="asset-edit" onSubmit={save}>
          <dl className="label-values asset-data">
            {!draft.source && (
              <div>
                <dt><label htmlFor={field('name')}>{t('assets.name')}</label></dt>
                <dd>
                  <input id={field('name')} required value={draft.name}
                    onChange={(e) => setEditing({ ...draft, name: e.target.value })} />
                </dd>
              </div>
            )}
            <div>
              <dt>{draft.source ? t('assets.kind') : <label htmlFor={field('kind')}>{t('assets.kind')}</label>}</dt>
              <dd>
                {draft.source ? a.kind : (
                  <select id={field('kind')} required value={draft.kindId}
                    onChange={(e) => setEditing({ ...draft, kindId: e.target.value })}>
                    {/* Its own kind until the list has come. */}
                    {kinds.data?.map((k) => <option key={k.id} value={k.id}>{k.name}</option>)
                      ?? <option value={a.kind_id}>{a.kind}</option>}
                  </select>
                )}
              </dd>
            </div>
            <div><dt>{t('asset.customer')}</dt><dd>{a.customer_name}</dd></div>
            {draft.source ? (
              <div><dt>{t('assets.whereItIs')}</dt><dd><WhereItIs asset={a} /></dd></div>
            ) : (
              <div>
                <dt><label htmlFor={field('site')}>{t('assets.ownSite')}</label></dt>
                <dd>
                  <select id={field('site')} value={draft.siteId}
                    onChange={(e) => setEditing({ ...draft, siteId: e.target.value })}>
                    <option value="">{t('assets.noSite')}</option>
                    {sites.map((s) => <option key={s.id} value={s.id}>{s.name}</option>)}
                  </select>
                </dd>
              </div>
            )}
            <div>
              <dt><label htmlFor={field('holder')}>{t('assets.holder')}</label></dt>
              <dd>
                <select id={field('holder')} value={draft.holderId}
                  onChange={(e) => setEditing({ ...draft, holderId: e.target.value })}>
                  <option value="">{t('assets.noHolder')}</option>
                  {holders.map((r) => (
                    <option key={r.id} value={r.id}>{requesterLabel(t, r.name, r.addresses[0])}</option>
                  ))}
                </select>
              </dd>
            </div>
            <div>
              <dt>{draft.source ? t('assets.serialNumber') : <label htmlFor={field('serial')}>{t('assets.serialNumber')}</label>}</dt>
              <dd>
                {draft.source ? (a.serial_number ?? none) : (
                  <input id={field('serial')} value={draft.serialNumber}
                    onChange={(e) => setEditing({ ...draft, serialNumber: e.target.value })} />
                )}
              </dd>
            </div>
            <div>
              <dt>{t('assets.hardwareUuid')}</dt>
              <dd>{a.hardware_uuid ? <span className="hardware-uuid">{a.hardware_uuid}</span> : none}</dd>
            </div>
          </dl>
          {draft.source && <p className="hint">{t('assets.suppliedHint')}</p>}
          <Problem error={kinds.error} />
          <Problem error={action.error} />
          <div className="move-foot">
            <button type="button" onClick={() => { setEditing(null); action.clear() }}>{t('action.cancel')}</button>
            <button type="submit" disabled={action.busy || !draft.kindId || !draft.name.trim()}>{t('action.save')}</button>
          </div>
        </form>
      </section>
    )
  }

  return (
    <section className="panel" aria-labelledby={`${id}-title`}>
      <div className="data-head">
        <h2 id={`${id}-title`}>{t('asset.data')}</h2>
        {editWith && (
          // Of an asset an add-on supplies, only the holder is the agents' to change.
          <button ref={editButton} type="button" className="link" disabled={action.busy}
            aria-label={a.source_addon ? t('assets.setHolderNamed', { name: a.name }) : t('assets.editNamed', { name: a.name })}
            onClick={() => { setEditing(draftOf(a)); action.clear() }}>
            {a.source_addon ? t('assets.setHolder') : t('action.edit')}
          </button>
        )}
      </div>
      <dl className="label-values asset-data">
        <div><dt>{t('assets.kind')}</dt><dd>{a.kind}</dd></div>
        <div><dt>{t('asset.customer')}</dt><dd><a href={customerHref(a.customer_id)}>{a.customer_name}</a></dd></div>
        <div><dt>{t('assets.whereItIs')}</dt><dd><WhereItIs asset={a} /></dd></div>
        <div>
          <dt>{t('assets.holder')}</dt>
          <dd>
            {a.holder
              ? <a href={requesterHref(a.holder.id)}>{requesterLabel(t, a.holder.name, a.holder.address)}</a>
              : none}
          </dd>
        </div>
        <div><dt>{t('assets.serialNumber')}</dt><dd>{a.serial_number ?? none}</dd></div>
        <div>
          <dt>{t('assets.hardwareUuid')}</dt>
          <dd>{a.hardware_uuid ? <span className="hardware-uuid">{a.hardware_uuid}</span> : none}</dd>
        </div>
      </dl>
      {editWith && !a.source_addon && (
        <button type="button" className="link danger" disabled={action.busy}
          aria-label={t('assets.retireNamed', { name: a.name })} onClick={retire}>
          {t('assets.retire')}
        </button>
      )}
      <Problem error={action.error} />
    </section>
  )
}

/** The add-on the asset comes from and those linked to it, each with its reference for it. */
function WhereItComesFrom({ asset: a }: { asset: AssetWithState }) {
  const { t } = useI18n()
  const id = useId()
  return (
    <section className="panel" aria-labelledby={`${id}-title`}>
      <h2 id={`${id}-title`}>{t('asset.whereFrom')}</h2>
      <ul className="items">
        <li>
          {a.source_addon ? (
            <>
              <strong>{addonName(a.source_addon)}</strong>
              <span className="marker">{t('asset.source')}</span>
              {a.reference && <span className="muted">{t('asset.reference', { reference: a.reference })}</span>}
            </>
          ) : t('asset.enteredHere')}
        </li>
        {a.linked_addons.map((l) => (
          <li key={l.addon}>
            <strong>{addonName(l.addon)}</strong>
            <span className="marker">{t('asset.linked')}</span>
            <span className="muted">{t('asset.reference', { reference: l.reference })}</span>
          </li>
        ))}
      </ul>
    </section>
  )
}
