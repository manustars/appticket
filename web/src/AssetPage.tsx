// An asset's page: its asset state and why, what each of its add-ons says of it now, its tickets
// and remote sessions, its data and where it comes from, its link proposals, and what the agent's
// role allows on it: remote access, opening a ticket on it, and editing or retiring it as its
// customer's assets are edited (only the holder of one an add-on supplies, which retires it itself),
// or linking one an add-on supplies into another asset of the customer that it is. A retired asset
// keeps its page, read-only, saying which asset it was linked into, if any: its add-ons are not
// asked about it, it offers no remote access, and no ticket can link it; neither is an offboarded
// customer's asset changed or given tickets.
import { useCallback, useEffect, useId, useLayoutEffect, useRef, useState, type FormEvent, type Ref } from 'react'
import {
  getAsset,
  getAssetLiveDetails,
  getCustomer,
  linkAssetInto,
  listAssetKinds,
  listAssetLinkProposals,
  listCustomerAssets,
  isNotFound,
  retireAsset,
  updateAsset,
  type Asset,
  type AssetWithState,
  type CustomerDetail,
  type OwnRefresh,
} from './api/client'
import { addonName, detailsFrom, displayNameOn } from './addon'
import { AddonPanel } from './AddonPanel'
import { AssetRemoteSessions } from './AssetRemoteSessions'
import { AssetTickets } from './AssetTickets'
import { AddonAnswer } from './AssetStateWord'
import { draftOf, type Draft } from './assetDraft'
import { DecidedLinkProposals, WhereItIs } from './Assets'
import { Card } from './Card'
import { useI18n } from './i18n/context'
import { KindIcon } from './KindIcon'
import { HeadRemoteAccess, RemoteAccessProblem } from './RemoteAccess'
import { NewTicketOnAsset } from './NewTicket'
import { PageHead } from './PageHead'
import { requesterLabel } from './people'
import { Problem } from './Problem'
import { AssetStateMark } from './StateMark'
import { Tag } from './Tag'
import { addonsOf, offersByView } from './remoteViews'
import { assetHref, assetsHref, customerHref, requesterHref } from './route'
import { useSession } from './session'
import { ticketsOfAsset } from './ticketsOfAsset'
import { useAction, useLoad } from './useAction'
import { useNow } from './useNow'
import { usePoll } from './usePoll'
import { useAssetRemoteSessions } from './useAssetRemoteSessions'
import { useRemoteAccess, type RemoteAccessOpener } from './useRemoteAccess'

/**
 * The page asks again every minute: an asset's state changes over minutes, and each refresh asks
 * its add-ons for their live details again, so not more often.
 */
const refreshMs = 60_000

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
  // null when they are not asked. When their answer came is kept, for its times to be counted from.
  const [answeredAt, setAnsweredAt] = useState(0)
  const now = useNow(answeredAt)
  const loadLive = useCallback(
    (ownRefresh: OwnRefresh) => (asking.current
      ? getAssetLiveDetails(id, ownRefresh).then((details) => {
        setAnsweredAt(Date.now())
        return details
      })
      : Promise.resolve(null)),
    [id])
  const live = useLoad(loadLive, onSignedOut)
  const opener = useRemoteAccess(onSignedOut)
  const sessions = useAssetRemoteSessions(id, onSignedOut)
  const loadTickets = useCallback((ownRefresh: OwnRefresh) => ticketsOfAsset(id, ownRefresh), [id])
  const tickets = useLoad(loadTickets, onSignedOut)
  const [refreshing, setRefreshing] = useState(false)
  const [openingTicket, setOpeningTicket] = useState(false)
  const openTicketButton = useRef<HTMLButtonElement>(null)
  // Once the asset is retired here the button pressed is gone: the keyboard, if it was left nowhere,
  // goes to the band or, when the asset was linked into another, to where it comes from.
  const band = useRef<HTMLElement>(null)
  const whereFrom = useRef<HTMLElement>(null)
  const afterRetiring = useRef<HTMLElement>(null)
  const retired = Boolean(a?.retired_at)
  useEffect(() => {
    if (!retired) return
    if (document.activeElement === document.body) afterRetiring.current?.focus()
    afterRetiring.current = null
  }, [retired])
  // Its details are being edited: it is not retired meanwhile, which would lose what was typed.
  const [editing, setEditing] = useState(false)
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
  if (isNotFound(asset.error)) {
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
    ? offersByView(addons, (addon) => detailsOf(addon)?.remote_access, (addon) => displayNameOn(a, addon))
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
        back={[{ href: assetsHref(), label: t('desk.assets') }, { href: customerHref(a.customer_id, 'assets'), label: a.customer_name }]}
        title={<>{kindIcon}{a.name}</>}
        line={a.kind}
        actions={<>
          {offers.length > 0 && <HeadRemoteAccess assetId={a.id} offers={offers} opener={headOpener} />}
          <button type="button" className="quiet" disabled={refreshing} onClick={() => void refreshNow()}>{t('asset.refresh')}</button>
        </>}
      />
      <div className="asset-page">
        <RemoteAccessProblem opener={opener} />
        <Problem error={asset.error} />
        <Problem error={live.error} />
        <Problem error={customer.error} />
        <StateBand ref={band} asset={a} notAsked={notAsked} openTicketRef={openTicketButton}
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
            <AddonPanel key={addon} asset={a} addon={addon} details={detailsOf(addon)} now={now}
              onAttempted={() => void reloadSessions()} onSignedOut={onSignedOut} />
          ))}
          <AssetTickets assetId={a.id} tickets={tickets} title={t('asset.tickets')} empty={t('asset.noTickets')} />
          <AssetRemoteSessions list={sessions} />
        </div>
        <div className="asset-side">
          <AssetData asset={a} editWith={manages && changeable ? c : null} onChanged={reloadAsset}
            onEditing={setEditing} onSignedOut={onSignedOut} />
          <WhereItComesFrom ref={whereFrom} asset={a}
            linksInto={manages && changeable && a.source_addon
              ? {
                  // Said also when the proposals could not be read: there may be some.
                  hasProposals: proposals.data?.some((p) => p.asset_id === a.id) ?? true,
                  onLinked: () => {
                    afterRetiring.current = whereFrom.current
                    return Promise.all([reloadAsset(), reloadTickets(), reloadProposals()])
                  },
                }
              : null}
            onSignedOut={onSignedOut} />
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
            onDiscarded={reloadProposals} onNoneLeft={() => whereFrom.current?.focus()} onSignedOut={onSignedOut} />
          {/* An asset an add-on supplies is retired by its source. */}
          {manages && changeable && !a.source_addon && !editing && (
            <Retire asset={a} onSignedOut={onSignedOut} onRetired={() => {
              afterRetiring.current = band.current
              return reloadAsset()
            }} />
          )}
        </div>
      </div>
    </>
  )
}

/**
 * The asset state and why: the worst its add-ons give it in their reads of all their assets at
 * once, with what each of them says there, its source first. A retired asset has its date instead,
 * an asset no add-on supplies or is linked to none. Beside it, "Open a ticket" for the agents who
 * may open one on the asset.
 */
function StateBand({ asset: a, notAsked, onOpenTicket, openTicketRef, ref }: {
  asset: AssetWithState
  /** Its add-ons are not asked about it, as the core asks none about an offboarded customer's assets. */
  notAsked: boolean
  /** Shows the form of a new ticket on the asset; null when it is not offered. */
  onOpenTicket: (() => void) | null
  openTicketRef: Ref<HTMLButtonElement>
  ref: Ref<HTMLElement>
}) {
  const { t, rich, formatTime } = useI18n()
  if (a.retired_at) {
    const into = a.linked_into
    return (
      <section className="state-band state-retired" aria-label={t('marker.retired')} ref={ref} tabIndex={-1}>
        <p className="state-why"><strong>{t('asset.retiredOn', { date: formatTime(a.retired_at) })}</strong></p>
        {into && a.source_addon && (
          <p>{rich('asset.linkedInto', {
            asset: into.name,
            addon: addonName(a.source_addon, a.source_addon_display_name),
            link: (inner) => <a href={assetHref(into.id)}>{inner}</a>,
          })}</p>
        )}
        <p className="hint">{t('asset.retiredHint')}</p>
      </section>
    )
  }
  const state = a.state ?? null
  const addons = addonsOf(a)
  return (
    <section className={`state-band state-${state ?? 'none'}`} aria-label={t('assetList.state')} ref={ref} tabIndex={-1}>
      <div className="state-why">
        <AssetStateMark state={state ?? 'none'}>{state ? t(`assetState.${state}`) : t('asset.noState')}</AssetStateMark>
        {/* When none of them has an entry, the line below says so. */}
        {a.state_by_addon.length > 0 && (
          <ul>
            {addons.map((addon) => (
              <li key={addon}>
                <strong>{addonName(addon, displayNameOn(a, addon))}</strong>{' '}
                <AddonAnswer entry={a.state_by_addon.find((e) => e.addon === addon)} />
              </li>
            ))}
          </ul>
        )}
      </div>
      {!state && (
        <p className="hint">
          {addons.length === 0 ? t('asset.noAddons') : notAsked ? t('asset.notAsked') : t('asset.noStateRead')}
        </p>
      )}
      {onOpenTicket && (
        <button ref={openTicketRef} type="button" className="primary band-action" onClick={onOpenTicket}>
          {t('asset.openTicket')}
        </button>
      )}
    </section>
  )
}

/**
 * The asset's own data: its kind, customer, where it is, holder, serial number and hardware UUID.
 * Those who manage the catalog edit it in place, as in the customer's assets: an asset entered by
 * hand its kind, name, serial number, own site and holder; one an add-on supplies only its holder,
 * its source changing the rest.
 */
function AssetData({ asset: a, editWith, onChanged, onEditing, onSignedOut }: {
  asset: AssetWithState
  /** Its customer, when the agent may change the asset: the sites and requesters to choose from. */
  editWith: CustomerDetail | null
  onChanged: () => Promise<void>
  /** Whether it is being edited, whenever that changes. */
  onEditing: (editing: boolean) => void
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
  const isEditing = draft !== null
  useEffect(() => onEditing(isEditing), [onEditing, isEditing])
  // Once the form is gone, by Cancel or Save, the focus goes back to Edit rather than nowhere.
  const editButton = useRef<HTMLButtonElement>(null)
  const wasEditing = useRef(false)
  useEffect(() => {
    if (wasEditing.current && !isEditing && document.activeElement === document.body) editButton.current?.focus()
    wasEditing.current = isEditing
  }, [isEditing])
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

  if (draft && editWith) {
    // An asset is put only at an active site, and given only to a requester who has not departed.
    const sites = editWith.sites.filter((s) => !s.retired_at)
    const holders = editWith.requester_list.filter((r) => !r.departed)
    const field = (name: string) => `${id}-${name}`
    return (
      <Card title={t('asset.data')}>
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
      </Card>
    )
  }

  return (
    <Card title={t('asset.data')} actions={editWith && (
      // Of an asset an add-on supplies, only the holder is the agents' to change.
      <button ref={editButton} type="button" disabled={action.busy}
        aria-label={a.source_addon ? t('assets.setHolderNamed', { name: a.name }) : t('assets.editNamed', { name: a.name })}
        onClick={() => { setEditing(draftOf(a)); action.clear() }}>
        {a.source_addon ? t('assets.setHolder') : t('action.edit')}
      </button>
    )}>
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
      <Problem error={action.error} />
    </Card>
  )
}

/** Retiring an asset entered by hand, for those who manage the catalog, and what it does. */
function Retire({ asset: a, onRetired, onSignedOut }: {
  asset: AssetWithState
  onRetired: () => Promise<void>
  onSignedOut: () => void
}) {
  const { t } = useI18n()
  const action = useAction(onSignedOut)

  function retire() {
    const question = a.holder
      ? t('assets.confirmRetireHeld', { name: a.name, holder: requesterLabel(t, a.holder.name, a.holder.address) })
      : t('assets.confirmRetire', { name: a.name })
    if (!window.confirm(question)) return
    void action.run(() => retireAsset(a.id)).then(async (ok) => { if (ok) await onRetired() })
  }

  return (
    <Card className="danger-zone">
      <div className="danger-row">
        <p className="hint">{t('asset.retireHint')}</p>
        <button type="button" className="danger" disabled={action.busy}
          aria-label={t('assets.retireNamed', { name: a.name })} onClick={retire}>
          {t('assets.retire')}
        </button>
      </div>
      <Problem error={action.error} />
    </Card>
  )
}

/**
 * The add-on the asset comes from and those linked to it, each with its reference for it; for an
 * asset an add-on supplies, the agents who may change it link it into another asset of its customer
 * that it is.
 */
function WhereItComesFrom({ asset: a, linksInto, onSignedOut, ref }: {
  asset: AssetWithState
  /**
   * Offered when the agent may link the asset into another: whether it has open link proposals,
   * and what to do once it is linked.
   */
  linksInto: { hasProposals: boolean; onLinked: () => Promise<unknown> } | null
  onSignedOut: () => void
  ref: Ref<HTMLElement>
}) {
  const { t } = useI18n()
  return (
    <Card title={t('asset.whereFrom')} ref={ref}>
      <ul className="items where-from">
        <li>
          {a.source_addon ? (
            <>
              <strong>{addonName(a.source_addon, a.source_addon_display_name)}</strong>
              <Tag>{t('asset.source')}</Tag>
              {a.reference && <span className="muted reference">{t('asset.reference', { reference: a.reference })}</span>}
            </>
          ) : t('asset.enteredHere')}
        </li>
        {a.linked_addons.map((l) => (
          <li key={l.addon}>
            <strong>{addonName(l.addon, l.addon_display_name ?? null)}</strong>
            <Tag>{t('asset.linked')}</Tag>
            <span className="muted reference">{t('asset.reference', { reference: l.reference })}</span>
          </li>
        ))}
      </ul>
      {linksInto && (
        <LinkInto asset={a} hasProposals={linksInto.hasProposals} onSignedOut={onSignedOut} onLinked={linksInto.onLinked} />
      )}
    </Card>
  )
}

/**
 * Whether the asset an add-on supplied may be linked into `other`, as the core allows. One that
 * another add-on of the asset knows too is offered all the same: the core refuses it saying what to
 * do in that add-on's system, which the agent would not learn from an asset missing from the list.
 */
function linkableInto(a: AssetWithState, other: Asset): boolean {
  const addon = a.source_addon
  return other.id !== a.id
    && !other.retired_at
    && other.source_addon !== addon
    && !other.linked_addons.some((l) => l.addon === addon)
    // Two hardware UUIDs that both exist and differ are two machines.
    && !(a.hardware_uuid && other.hardware_uuid && a.hardware_uuid !== other.hardware_uuid)
}

/**
 * "Link to another asset…": for the pair no link proposal matched, the agent picks among the
 * customer's other active assets, by name, kind and site, the one this asset an add-on supplied is,
 * and confirms what follows: the add-on is linked to it with its reference, this asset is retired,
 * the tickets that are not closed refer to the chosen one instead, and what else this one has
 * passes to it: the services that run on it, its linked add-ons, its open link proposals and, unless
 * that one has one, its holder.
 */
function LinkInto({ asset: a, hasProposals, onLinked, onSignedOut }: {
  asset: AssetWithState
  hasProposals: boolean
  onLinked: () => Promise<unknown>
  onSignedOut: () => void
}) {
  const { t } = useI18n()
  const id = useId()
  const action = useAction(onSignedOut)
  const [open, setOpen] = useState(false)
  const [chosen, setChosen] = useState('')
  // The customer's assets to choose from, read once the agent opens the form.
  const customerId = a.customer_id
  const loadAssets = useCallback(
    () => (open ? listCustomerAssets(customerId) : Promise.resolve(null)),
    [open, customerId])
  const assets = useLoad(loadAssets, onSignedOut)
  // Once the form is gone, by Cancel or once linked, the focus goes back to the button that opened
  // it rather than nowhere.
  const openButton = useRef<HTMLButtonElement>(null)
  const wasOpen = useRef(false)
  useEffect(() => {
    if (wasOpen.current && !open && document.activeElement === document.body) openButton.current?.focus()
    wasOpen.current = open
  }, [open])
  const addon = addonName(a.source_addon ?? '', a.source_addon_display_name)
  const candidates = assets.data?.filter((other) => linkableInto(a, other)) ?? []
  // None once the asset chosen is no longer among those to choose from.
  const into = candidates.find((other) => other.id === chosen)

  function link(event: FormEvent) {
    event.preventDefault()
    if (!into || !a.reference) return
    const names = { name: a.name, asset: into.name }
    const holder = a.holder && requesterLabel(t, a.holder.name, a.holder.address)
    const question = [
      t('asset.confirmLinkInto', { ...names, addon, reference: a.reference }),
      // Said whether any runs on it or not, which the page does not read.
      t('asset.confirmLinkIntoServices', names),
      a.linked_addons.length > 0 && t('asset.confirmLinkIntoAddons', {
        ...names,
        addons: a.linked_addons.map((l) => addonName(l.addon, l.addon_display_name ?? null)).join(', '),
      }),
      hasProposals && t('asset.confirmLinkIntoProposals', names),
      holder && (into.holder
        ? t('asset.confirmLinkIntoHolderStays', {
            ...names,
            holder: requesterLabel(t, into.holder.name, into.holder.address),
            previous: holder,
          })
        : t('asset.confirmLinkIntoHolder', { ...names, holder })),
      t('asset.confirmLinkIntoForGood'),
    ].filter(Boolean).join('\n\n')
    if (!window.confirm(question)) return
    void action.run(() => linkAssetInto(a.id, into.id)).then(async (ok) => {
      if (!ok) {
        // A refusal may come from assets changed since they were read, one retired meanwhile:
        // read them again, so that the form offers what the core takes.
        void assets.reload()
        return
      }
      setOpen(false)
      setChosen('')
      await onLinked()
    })
  }

  if (!open) {
    return (
      <button ref={openButton} type="button" className="link"
        onClick={() => { setOpen(true); action.clear() }}>
        {t('asset.linkInto')}
      </button>
    )
  }
  return (
    <form className="link-into" aria-labelledby={`${id}-title`} onSubmit={link}>
      <h3 id={`${id}-title`}>{t('asset.linkIntoTitle')}</h3>
      <p className="hint">{t('asset.linkIntoHint', { name: a.name, addon })}</p>
      <label>
        {t('asset.linkIntoChoose')}
        <select value={into?.id ?? ''} disabled={!assets.data || candidates.length === 0}
          onChange={(e) => setChosen(e.target.value)}>
          <option value="">
            {!assets.data ? (assets.error === null ? t('links.loading') : t('asset.choose'))
              : candidates.length === 0 ? t('asset.linkIntoNone', { addon }) : t('asset.choose')}
          </option>
          {candidates.map((other) => (
            <option key={other.id} value={other.id}>
              {[other.name, other.kind, other.at_site?.name].filter(Boolean).join(' · ')}
            </option>
          ))}
        </select>
      </label>
      <Problem error={assets.error ?? action.error} />
      <div className="move-foot">
        <button type="button" onClick={() => { setOpen(false); setChosen(''); action.clear() }}>{t('action.cancel')}</button>
        <button type="submit" disabled={action.busy || !into}>{t('action.link')}</button>
      </div>
    </form>
  )
}
