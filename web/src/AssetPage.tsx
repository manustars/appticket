// An asset's page: its asset state and why, what each of its add-ons says of it now, its data and
// where it comes from, and remote access for the agents whose role allows it. It only reads:
// assets are still changed among their customer's. A retired asset keeps its page, read-only: its
// add-ons are not asked about it and it offers no remote access.
import { useCallback, useEffect, useId, useLayoutEffect, useRef, useState } from 'react'
import {
  getAsset,
  getAssetLiveDetails,
  Refused,
  type AssetLiveDetails,
  type AssetWithState,
  type OwnRefresh,
  type RemoteAccessView,
} from './api/client'
import { addonName, inLanguage } from './addon'
import { WhereItIs } from './Assets'
import { useI18n } from './i18n/context'
import { RemoteAccess, RemoteAccessProblem } from './LiveDetails'
import { PageHead } from './PageHead'
import { requesterLabel } from './people'
import { Problem } from './Problem'
import { customerHref, customersHref, requesterHref } from './route'
import { useSession } from './session'
import { useLoad } from './useAction'
import { usePoll } from './usePoll'
import { useRemoteAccess, type RemoteAccessOpener } from './useRemoteAccess'

/**
 * The page asks again every minute: an asset's state changes over minutes, and each refresh asks
 * its add-ons for their live details again, so not more often.
 */
const refreshMs = 60_000

/** The views in the product's order, which the head's buttons keep. */
const views: readonly RemoteAccessView[] = ['desktop', 'terminal', 'files']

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
  const [refreshing, setRefreshing] = useState(false)

  const { reload: reloadAsset } = asset
  const { reload: reloadLive } = live
  // Whether the latest refresh was the UI's own, on its timer: a read of the live details that the
  // asset it brought sets off is the UI's own too, not the agent's activity (ADR 0013).
  const ownLatest = useRef<OwnRefresh>(false)
  const refresh = useCallback((ownRefresh: OwnRefresh) => {
    ownLatest.current = ownRefresh
    return Promise.all([reloadAsset(ownRefresh), reloadLive(ownRefresh)])
  }, [reloadAsset, reloadLive])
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
        <PageHead back={{ href: customersHref, label: t('customer.back') }} title={t('asset.notFound')} />
        <p className="notice">{t('asset.notFoundHint')}</p>
      </div>
    )
  }
  if (!a) {
    return (
      <div className="page">
        <PageHead back={{ href: customersHref, label: t('customer.back') }} />
        <Problem error={asset.error} />
      </div>
    )
  }

  // Its source first, then the add-ons linked to it, which come by name.
  const addons = [...(a.source_addon ? [a.source_addon] : []), ...a.linked_addons.map((l) => l.addon)]
  // What each add-on says now: undefined while it is asked, null when it did not say. The core
  // answers nothing at all when it asks none of them, as for an offboarded customer's assets.
  const notAsked = asks && live.data?.length === 0
  const detailsOf = (addon: string): AssetLiveDetails['details'] | undefined => {
    if (!live.data) return live.error ? null : undefined
    return live.data.find((d) => d.addon === addon)?.details ?? null
  }
  const offers = active && can('assets.remote_control') ? offersByView(addons, detailsOf) : []

  return (
    <>
      <PageHead
        back={{ href: customerHref(a.customer_id), label: t('asset.back', { customer: a.customer_name }) }}
        title={<><KindMark />{a.name}</>}
        line={a.kind}
        actions={<>
          {offers.length > 0 && <HeadRemoteAccess assetId={a.id} offers={offers} opener={opener} />}
          <button type="button" disabled={refreshing} onClick={() => void refreshNow()}>{t('asset.refresh')}</button>
        </>}
      />
      <div className="asset-page">
        <RemoteAccessProblem opener={opener} />
        <Problem error={asset.error} />
        <Problem error={live.error} />
        <StateBand asset={a} notAsked={notAsked} />
        {asks && !notAsked && (
          <div className="asset-main">
            {addons.map((addon) => (
              <AddonPanel key={addon} asset={a} addon={addon} details={detailsOf(addon)} onSignedOut={onSignedOut} />
            ))}
          </div>
        )}
        <div className="asset-side">
          <AssetData asset={a} />
          <WhereItComesFrom asset={a} />
        </div>
      </div>
    </>
  )
}

/**
 * Where the asset kind's icon goes, a generic mark until the kinds have icons of their own (#268).
 * The kind is in words beside the title.
 */
function KindMark() {
  return (
    <svg className="kind-mark" viewBox="0 0 24 24" width="24" height="24" aria-hidden="true" focusable="false"
      fill="none" stroke="currentColor" strokeWidth="1.75" strokeLinejoin="round">
      <path d="M12 3 4 7.5v9L12 21l8-4.5v-9L12 3ZM4 7.5 12 12l8-4.5M12 12v9" />
    </svg>
  )
}

/** An add-on that offers a view, and whether the asset can be reached through it now. */
interface Offer {
  addon: string
  online: boolean
}

/** A view of remote access and the add-ons that offer it. */
interface ViewOffers {
  view: RemoteAccessView
  offers: Offer[]
}

/**
 * The views offered on the asset, each with the add-ons that offer it, as their live details say:
 * the core reads them again when a view is opened, so only what they offer now is shown.
 */
function offersByView(
  addons: string[],
  detailsOf: (addon: string) => AssetLiveDetails['details'] | undefined,
): ViewOffers[] {
  return views.map((view) => ({
    view,
    offers: addons.flatMap((addon) => {
      const offered = detailsOf(addon)?.remote_access
      return offered?.views.includes(view) ? [{ addon, online: offered.online }] : []
    }),
  })).filter((v) => v.offers.length > 0)
}

/**
 * Desktop, Terminal and Files at the top of the page: a button opens the view through the one
 * add-on that offers it; when several do, it opens a small menu naming them, so that the agent can
 * fall back on another when one does not work.
 */
function HeadRemoteAccess({ assetId, offers, opener }: {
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
 * date instead, an asset no add-on supplies or is linked to none.
 */
function StateBand({ asset: a, notAsked }: {
  asset: AssetWithState
  /** Its add-ons are not asked about it, as the core asks none about an offboarded customer's assets. */
  notAsked: boolean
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
  const why = state === 'problem' || state === 'warning'
    ? a.state_by_addon.find((e) => e.state === state) ?? null
    : null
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
    </div>
  )
}

/**
 * What one add-on says of the asset now, as its live details: its state, every value and link it
 * gives, and the views of remote access it offers to the agents whose role allows it.
 */
function AddonPanel({ asset: a, addon, details, onSignedOut }: {
  asset: AssetWithState
  addon: string
  /** Undefined while it is asked; null when it did not answer in time, or could not. */
  details: AssetLiveDetails['details'] | undefined
  onSignedOut: () => void
}) {
  const { t, locale } = useI18n()
  const { can } = useSession()
  const id = useId()
  const name = addonName(addon)
  return (
    <section className="panel addon-panel" aria-labelledby={`${id}-title`}>
      <div className="addon-head">
        <h2 id={`${id}-title`}>{name}</h2>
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
        <RemoteAccess assetId={a.id} addon={addon} offered={details.remote_access} onSignedOut={onSignedOut} />
      )}
    </section>
  )
}

/** The asset's own data: its kind, customer, where it is, holder, serial number and hardware UUID. */
function AssetData({ asset: a }: { asset: AssetWithState }) {
  const { t } = useI18n()
  const id = useId()
  return (
    <section className="panel" aria-labelledby={`${id}-title`}>
      <h2 id={`${id}-title`}>{t('asset.data')}</h2>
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
