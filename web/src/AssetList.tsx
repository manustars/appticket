// The asset list: the assets of every customer within the agent's customer access, grouped by their
// asset state, worst first, so that what needs the agent is on top (ADR 0015). The core gives the
// whole list the filters pick, with each asset's state and what each of its add-ons says of it in
// their reads of all their assets at once; the list groups, counts and pages it here
// (assetGroups.ts). A customer's page shows the same list, of its assets alone, naming the open
// problems of those with a problem or a warning.
import {
  useCallback, useEffect, useImperativeHandle, useMemo, useRef, useState, type ReactNode, type Ref, type RefObject,
} from 'react'
import {
  getAssetLiveDetails,
  getCustomer,
  listAllCustomers,
  listAssetKinds,
  listAssets,
  type AssetKind,
  type AssetLiveDetails,
  type AssetQuery,
  type AssetWithState,
  type CustomerDetail,
  type CustomerSummary,
  type OwnRefresh,
  Unauthorized,
} from './api/client'
import { addonName, displayNameOn } from './addon'
import { assetGroups, groupAssets, groupsShown, type AssetGroup, type GroupedAssets } from './assetGroups'
import { WhereItIs } from './Assets'
import { AddonAnswer, AssetStateWord } from './AssetStateWord'
import { Card } from './Card'
import { CompactSelect } from './CompactSelect'
import { CountBox } from './CountBox'
import { CustomerOptions } from './FilterOptions'
import { useI18n } from './i18n/context'
import { KindIcon } from './KindIcon'
import { LiveProblems } from './LiveDetails'
import { LoadingOver } from './LoadingOver'
import { useStatesAlone } from './narrow'
import { RemoteAccessProblem } from './RemoteAccess'
import { PageHead } from './PageHead'
import { requesterLabel } from './people'
import { Problem } from './Problem'
import { addonsOf, offersByView } from './remoteViews'
import {
  assetHref,
  assetsHref,
  customerHref,
  defaultAssetFilters,
  defaultFilters,
  parseRoute,
  replace,
  requesterHref,
  ticketsHref,
  type AssetFilters,
} from './route'
import { useSession } from './session'
import { useLoad, type Loaded } from './useAction'
import { usePoll } from './usePoll'
import { useRemoteAccess, type RemoteAccessOpener } from './useRemoteAccess'

/** Asset states change over minutes, and each refresh may ask every add-on again: not more often. */
const refreshMs = 60_000

/** The last group, the assets that need nothing, is shown this many at a time. */
const page = 50

/** How long typing pauses before the search is sent. */
const searchDelay = 300

/**
 * On a customer's page, the most assets with a problem or a warning whose live details are asked,
 * to name their open problems, and how many of those reads are under way at once: each add-on is
 * asked at most 8 reads at a time for one request of the agents (ADR 0015).
 */
const namedAtMost = 20
const readsAtOnce = 4

/** What the core is asked for: the group is picked here, among the assets it gives. */
const queryOf = (f: AssetFilters): AssetQuery => ({
  q: f.q || undefined,
  customer: f.customer || undefined,
  site: f.site || undefined,
  kind: f.kind || undefined,
  addon: f.addon || undefined,
  include_retired: f.retired ? 'true' : undefined,
})

/** The filters in the address now, which may be newer than the ones this render saw. */
function currentFilters(): AssetFilters {
  const route = parseRoute(window.location.hash)
  return route.view === 'assets' ? route.filters : defaultAssetFilters
}

/**
 * Changes the address in place: going back leaves the list rather than undoing each filter, as the
 * ticket list's filters do.
 */
function setFilters(change: Partial<AssetFilters>) {
  replace(assetsHref({ ...currentFilters(), ...change }))
}

/** The Assets section: the list across the agent's customers, its filters in the address. */
export function AssetList({ filters, onSignedOut }: { filters: AssetFilters; onSignedOut: () => void }) {
  const { t } = useI18n()
  return (
    <AssetStates filters={filters} onFilters={setFilters} onSignedOut={onSignedOut}
      above={(assets) => <PageHead title={t('desk.assets')} line={assets && <CountLine assets={assets} />} />} />
  )
}

/** What a page holding the list may ask of it. */
export interface AssetListHandle {
  /** Asks for the list again, keeping it shown meanwhile, after a change made beside it. */
  reload: () => Promise<void>
}

/**
 * The same list on a customer's page, of that customer's assets alone and without the customer
 * filter. Its filters stay on the page: the address is the customer's.
 */
export function CustomerAssetList({ customer, above, ref, onSignedOut }: {
  /** The customer, as its page read it last. */
  customer: CustomerDetail
  /** What the card shows above the count boxes, from the assets listed (null while they load). */
  above: (assets: AssetWithState[] | null) => ReactNode
  ref: Ref<AssetListHandle>
  onSignedOut: () => void
}) {
  const [filters, setFilters] = useState(defaultAssetFilters)
  const onFilters = useCallback((change: Partial<AssetFilters>) => setFilters((f) => ({ ...f, ...change })), [])
  return (
    <AssetStates filters={filters} onFilters={onFilters} onSignedOut={onSignedOut} above={above}
      pageCustomer={customer} handle={ref} />
  )
}

/** How many assets are listed, and of how many customers. */
function CountLine({ assets }: { assets: AssetWithState[] }) {
  const { t } = useI18n()
  return t('assetList.countLine', {
    assets: t('assetList.assetCount', { count: assets.length }),
    customers: t('assetList.customerCount', { count: new Set(assets.map((a) => a.customer_id)).size }),
  })
}

/**
 * The count boxes, the filters and the assets in their groups, asked again every minute. `above`
 * draws what comes above the boxes from the assets listed, null while they load. In the Assets
 * section the assets are a card; a customer's page holds the whole list in one of its own.
 */
function AssetStates({ filters, onFilters, onSignedOut, above, pageCustomer = null, handle }: {
  filters: AssetFilters
  onFilters: (change: Partial<AssetFilters>) => void
  onSignedOut: () => void
  above: (assets: AssetWithState[] | null) => ReactNode
  /**
   * The customer whose page the list is on, as the page read it last: the list is of its assets
   * alone, and its filters never name a customer. Null in the Assets section.
   */
  pageCustomer?: CustomerDetail | null
  handle?: Ref<AssetListHandle>
}) {
  const { t } = useI18n()
  const { can } = useSession()
  // The core is asked again only when what it is asked changes, not when a count box picks a
  // group. On a customer's page, also whenever the page reads the customer again (the whole
  // customer, not only its id), as a site retired or a requester departed changes where its assets
  // are and who holds them.
  const { q, customer, site, kind, addon, retired } = filters
  // Whether the latest read of the list was the UI's own, on its timer: the reads of live details
  // its answer sets off are the UI's own too, not the agent's activity (ADR 0013).
  const ownLatest = useRef<OwnRefresh>(false)
  const load = useCallback(
    (ownRefresh: OwnRefresh) => {
      ownLatest.current = ownRefresh
      return listAssets(
        queryOf({ group: '', q, customer: pageCustomer ? pageCustomer.id : customer, site, kind, addon, retired }), ownRefresh)
    },
    [q, pageCustomer, customer, site, kind, addon, retired])
  const query = assetsHref({ ...filters, group: '' })
  const assets = useLoad(load, onSignedOut)
  const { reload } = assets
  useImperativeHandle(handle, () => ({ reload: () => reload() }), [reload])
  // While the list for other filters loads, which may take seconds on a slow add-on, the last one
  // stays, so that the count boxes and the search field do not jump, and the list says it is
  // loading. When that load fails, the last list is not shown under filters it was not asked for.
  const [last, setLast] = useState<AssetWithState[] | null>(null)
  if (assets.data && assets.data !== last) setLast(assets.data)
  const loading = assets.data === null && assets.error === null
  const listed = assets.data ?? (assets.error === null ? last : null)
  // On a customer's page, of the assets listed: while the list for other filters loads, the last
  // one's names stay with it, without asking again. A window too narrow for the column that shows
  // them asks for none.
  const statesAlone = useStatesAlone()
  const liveOf = useProblemNames(pageCustomer !== null && !statesAlone ? listed : null, ownLatest, onSignedOut)
  // The customers, for the filter and to tell which are offboarded, whose assets' add-ons the core
  // does not ask: whether each is offboarded, by id, null until they are known. On a customer's page,
  // only that customer, as the page read it, which follows its offboarding or bringing back there;
  // it is read here only at the minute's refresh, which follows one made elsewhere while the page is
  // open, and the page's next read takes over again.
  const loadCustomers = useCallback(
    (ownRefresh: OwnRefresh) => (!pageCustomer ? listAllCustomers(ownRefresh)
      : ownRefresh ? getCustomer(pageCustomer.id, ownRefresh).then((c) => [c])
        : Promise.resolve([pageCustomer])),
    [pageCustomer])
  const customers = useLoad<CustomerSummary[]>(loadCustomers, onSignedOut)
  const offboarded = useMemo(() => {
    const known = customers.data ?? (pageCustomer && [pageCustomer])
    return known && new Map(known.map((c) => [c.id, Boolean(c.offboarded_at)]))
  }, [customers.data, pageCustomer])
  // Every minute, the customers first, so that one offboarded meanwhile is known as such when the
  // list comes, then the list.
  usePoll(async (ownRefresh) => {
    await customers.reload(ownRefresh)
    await assets.reload(ownRefresh)
  }, refreshMs)
  const opener = useRemoteAccess(onSignedOut)
  const groups = useMemo(() => listed && groupAssets(listed), [listed])
  // The last group's page: back to the first 50 whenever the list is asked for something else.
  const [paging, setPaging] = useState({ query, shown: page })
  if (paging.query !== query) setPaging({ query, shown: page })
  const narrowed = query !== assetsHref(defaultAssetFilters)
  // On the page of a customer without assets: an offboarded one gets no more, else the form under the list adds them.
  const noneOf = (customer: { offboarded_at?: string | null }) => {
    if (customer.offboarded_at) return t('assetList.customerNone')
    return can('catalog.manage') ? t('assetList.customerEmptyAdd', { action: t('assets.add') }) : t('assetList.customerEmpty')
  }

  const groupsInTable = groups ? groupsShown(groups, filters.group) : []

  const list = (
    <>
      <Problem error={assets.error} />
      <RemoteAccessProblem opener={opener} />
      <LoadingOver table={groupsInTable.length > 0} words={loading ? t('assetList.loading') : ''} />
      {listed?.length === 0 && (
        <p className="empty">
          {narrowed ? t('assetList.noMatch') : pageCustomer ? noneOf(pageCustomer) : t('assetList.empty')}
        </p>
      )}
      {/* A group picked by its box may have no assets, or come to have none at a refresh. */}
      {listed && listed.length > 0 && groupsInTable.length === 0 && filters.group && (
        <p className="empty">{t('assetList.groupEmpty', { group: t(groupLabels[filters.group]) })}</p>
      )}
      {groups && groupsInTable.length > 0 && (
        <AssetTable groups={groups} inTable={groupsInTable} shown={paging.shown} busy={loading} offboarded={offboarded}
          namesCustomer={!pageCustomer} liveOf={liveOf} remote={can('assets.remote_control') ? opener : null}
          onMore={() => setPaging({ query, shown: paging.shown + page })} />
      )}
    </>
  )

  return (
    <div className="asset-list">
      {above(listed)}
      {groups && <GroupBoxes groups={groups} picked={filters.group} onPick={(group) => onFilters({ group })} />}
      <AssetFilterBar filters={filters} pageCustomer={pageCustomer} listed={listed} customers={customers}
        onFilters={onFilters} onSignedOut={onSignedOut} />
      {pageCustomer ? list : <Card>{list}</Card>}
    </div>
  )
}

/**
 * The live details of the listed assets with a problem or a warning, by asset id, to name their
 * open problems: the first 20, those with a problem first, each asked of its add-ons whenever
 * another `list` comes, so again after each of the list's own refreshes, four at a time, a round
 * starting once the reads of the one before have ended. Asking
 * every asset listed is what the read of all their states at once spares the add-ons (ADR 0015). An
 * asset keeps what was read of it until it is read again, so that a row that moves to another group
 * keeps its names; a read that fails forgets it, as its problems may have closed since. `own` says
 * whether the list's latest read was the UI's own, which the reads it sets off then are too. Empty
 * without a list, as in the Assets section.
 */
function useProblemNames(
  list: AssetWithState[] | null,
  own: RefObject<OwnRefresh>,
  onSignedOut: () => void,
): ReadonlyMap<string, AssetLiveDetails[]> {
  const asked = useMemo(() => {
    if (!list) return []
    const { problem, warning } = groupAssets(list)
    return [...problem, ...warning].slice(0, namedAtMost).map((a) => a.id)
  }, [list])
  const [live, setLive] = useState<ReadonlyMap<string, AssetLiveDetails[]>>(() => new Map())
  // The round under way, which the next one waits for, so that never more than four reads are.
  const previous = useRef<Promise<unknown>>(Promise.resolve())
  useEffect(() => {
    const ownRefresh = own.current
    // A later list starts a round of its own: this one starts no more reads, and its answers in
    // flight are left out.
    let stopped = false
    let next = 0
    async function readNext() {
      while (!stopped && next < asked.length) {
        const id = asked[next++]
        try {
          const details = await getAssetLiveDetails(id, ownRefresh)
          if (!stopped) setLive((was) => new Map(was).set(id, details))
        } catch (e) {
          if (stopped) return
          if (e instanceof Unauthorized) {
            stopped = true
            onSignedOut()
          } else {
            setLive((was) => new Map([...was].filter(([known]) => known !== id)))
          }
        }
      }
    }
    previous.current = previous.current.then(() => {
      if (stopped) return
      // What was read of an asset no longer asked about is forgotten, so that one asked about
      // again later shows nothing read long before.
      setLive((was) => new Map([...was].filter(([id]) => asked.includes(id))))
      return Promise.all(Array.from({ length: Math.min(readsAtOnce, asked.length) }, () => readNext()))
    })
    return () => {
      stopped = true
    }
  }, [asked, own, onSignedOut])
  // Until its round forgets it, what was read of an asset no longer asked about, as one that is
  // fine now, is not shown either.
  return useMemo(() => new Map([...live].filter(([id]) => asked.includes(id))), [live, asked])
}

/** Each group's words, as its count box and its heading in the table say them. */
const groupLabels = {
  problem: 'assetList.group.problem',
  warning: 'assetList.group.warning',
  no_answer: 'assetList.group.no_answer',
  fine: 'assetList.group.fine',
} as const

/** What the count of a group with assets asks for: attention now, or soon; the others need none. */
const groupTones = { problem: 'danger', warning: 'warn', no_answer: undefined, fine: undefined } as const

/**
 * The four count boxes on top: how many of the assets listed are in each group. Pressing one shows
 * that group alone, pressing it again all of them; the boxes keep counting every group.
 */
function GroupBoxes({ groups, picked, onPick }: {
  groups: GroupedAssets
  picked: AssetGroup | ''
  onPick: (group: AssetGroup | '') => void
}) {
  const { t, formatNumber } = useI18n()
  return (
    <div className="count-boxes" role="group" aria-label={t('assetList.groups')}>
      {assetGroups.map((group) => (
        <CountBox key={group} label={t(groupLabels[group])} value={formatNumber(groups[group].length)}
          tone={groupTones[group]} empty={groups[group].length === 0}
          pressed={picked === group} onPress={() => onPick(picked === group ? '' : group)} />
      ))}
    </div>
  )
}

/**
 * The assets as rows, in the groups `inTable`, each under its heading with its count. The last
 * group shows 50 rows, then 50 more at each click.
 */
function AssetTable({ groups, inTable, shown, busy, offboarded, namesCustomer, liveOf, remote, onMore }: {
  groups: GroupedAssets
  inTable: AssetGroup[]
  shown: number
  /** The list for other filters is loading: these rows are the last ones. */
  busy: boolean
  /** Whether each customer is offboarded, by id; null until the customers are known. */
  offboarded: ReadonlyMap<string, boolean> | null
  /** Each row names its customer beside its site: not on the customer's own page. */
  namesCustomer: boolean
  /** The live details read of assets with a problem or a warning, by id, whose rows name their problems. */
  liveOf: ReadonlyMap<string, AssetLiveDetails[]>
  /** Opens remote access, for agents whose role controls assets remotely; null for the others. */
  remote: RemoteAccessOpener | null
  onMore: () => void
}) {
  const { t } = useI18n()
  const columns = remote ? 7 : 6
  return (
    // The table scrolls on its own where it is wider than the window, under the boxes and filters; in
    // a narrow one it keeps the asset and its state alone (index.css), the rest being on its page.
    <div className="table-scroll" aria-busy={busy}>
      <table className="asset-table">
        <thead>
          <tr>
            <th>{t('assetList.asset')}</th>
            <th>{t('assetList.state')}</th>
            <th>{t('assetList.addonsSay')}</th>
            <th>{namesCustomer ? t('assetList.customerAndSite') : t('assetList.site')}</th>
            <th>{t('assets.holder')}</th>
            <th className="figure">{t('assetList.activeTickets')}</th>
            {remote && <th>{t('asset.remoteAccess')}</th>}
          </tr>
        </thead>
        {inTable.map((group) => {
          const rows = group === 'fine' ? groups[group].slice(0, shown) : groups[group]
          const left = groups[group].length - rows.length
          return (
            <tbody key={group}>
              <tr className="group-row">
                <th scope="rowgroup" colSpan={columns}>
                  {t('assetList.groupHeading', { group: t(groupLabels[group]), count: groups[group].length })}
                </th>
              </tr>
              {rows.map((a) => (
                <AssetRow key={a.id} asset={a} offboarded={offboarded?.get(a.customer_id) ?? null}
                  namesCustomer={namesCustomer} live={liveOf.get(a.id) ?? null} remote={remote} />
              ))}
              {left > 0 && (
                <tr className="more-row">
                  <td colSpan={columns}>
                    <button type="button" className="link" onClick={onMore}>
                      {t('assetList.showMore', { count: Math.min(left, page) })}
                    </button>
                    <span className="muted"> · {t('assetList.notShown', { count: left })}</span>
                  </td>
                </tr>
              )}
            </tbody>
          )
        })}
      </table>
    </div>
  )
}

/**
 * One asset: its name and kind, its state, what each add-on says, where it is, who holds it and
 * how many of its tickets are not closed.
 */
function AssetRow({ asset: a, offboarded, namesCustomer, live, remote }: {
  asset: AssetWithState
  /** Its customer is offboarded; null while that is not known. */
  offboarded: boolean | null
  /** It names its customer beside its site. */
  namesCustomer: boolean
  /** Its live details, by add-on, when they were read to name its open problems; null otherwise. */
  live: AssetLiveDetails[] | null
  remote: RemoteAccessOpener | null
}) {
  const { t, formatNumber } = useI18n()
  const addons = addonsOf(a)
  return (
    // The row of an asset with a problem or a warning has an edge in its colour on its left (index.css).
    <tr className={a.state ? `state-${a.state}` : undefined}>
      <td>
        <div className="asset-name">
          {/* Left out for screen readers: the kind is in words under the name. */}
          <span aria-hidden="true"><KindIcon icon={a.kind_icon} name={a.kind} /></span>
          <span>
            <a href={assetHref(a.id)}>{a.name}</a>
            <span className="asset-kind">{a.kind}</span>
          </span>
        </div>
      </td>
      <td><AssetStateWord asset={a} /></td>
      <td><AddonLines asset={a} addons={addons} offboarded={offboarded} live={live} /></td>
      <td>
        {namesCustomer ? (
          <>
            <a href={customerHref(a.customer_id)}>{a.customer_name}</a>
            <span className="asset-site"><WhereItIs asset={a} /></span>
          </>
        ) : <WhereItIs asset={a} />}
      </td>
      <td>
        {a.holder
          ? <a href={requesterHref(a.holder.id)}>{requesterLabel(t, a.holder.name, a.holder.address)}</a>
          : <span className="muted">—</span>}
      </td>
      <td className="figure">
        {/* The count the core gives with the asset, and the same tickets in the ticket list, whose
            default states are those not closed. */}
        {a.active_tickets > 0 ? (
          <a href={ticketsHref({ ...defaultFilters, asset: a.id })}
            aria-label={t('assetList.activeTicketsOf', { count: a.active_tickets, name: a.name })}>
            {formatNumber(a.active_tickets)}
          </a>
        ) : <span className="muted">{formatNumber(0)}</span>}
      </td>
      {remote && <td><RowRemoteAccess asset={a} opener={remote} /></td>}
    </tr>
  )
}

/**
 * What each of the asset's add-ons says of it now, a line each, in words: its state and summary,
 * that it did not answer in time, or that it gives no state, as an add-on that does not offer the
 * read of all its assets does. The add-ons of a retired asset, and of an offboarded customer's, are
 * not asked; an asset no add-on supplies or is linked to says where it comes from. An entry from
 * any add-on means they were asked; without one, while the customers are not known (`offboarded`
 * null), the line says only that no add-on gives a state, which is true either way. Under an
 * add-on's line, the names of the open problems its live details give, when they were read.
 */
function AddonLines({ asset: a, addons, offboarded, live }: {
  asset: AssetWithState
  addons: string[]
  offboarded: boolean | null
  /** The asset's live details, by add-on; null when they are not read. */
  live: AssetLiveDetails[] | null
}) {
  const { t } = useI18n()
  if (addons.length === 0) return <span className="muted">{t('asset.enteredHere')}</span>
  if (a.retired_at) return <span className="muted">{t('assetList.retiredNotAsked')}</span>
  if (a.state_by_addon.length === 0 && offboarded !== false) {
    return <span className="muted">{offboarded ? t('assetList.offboardedNotAsked') : t('assetList.addonsNoState')}</span>
  }
  return (
    <ul className="addon-lines">
      {addons.map((addon) => {
        const entry = a.state_by_addon.find((e) => e.addon === addon)
        const details = live?.find((d) => d.addon === addon)?.details
        return (
          <li key={addon}>
            <strong>{addonName(addon, displayNameOn(a, addon))}</strong>{' '}
            <AddonAnswer entry={entry} />
            {details && <LiveProblems details={details} brief />}
          </li>
        )
      })}
    </ul>
  )
}

/**
 * The views of remote access the asset's add-ons offer, a button each. A view opens through the
 * first add-on offering it, its source then those linked to it, that can reach the asset now; when
 * none can, the button stays, cannot be pressed, and says why in words: once beside the buttons
 * when none of the views can be opened, else on each that cannot. The asset's page lets the agent
 * pick the add-on.
 */
function RowRemoteAccess({ asset: a, opener }: { asset: AssetWithState; opener: RemoteAccessOpener }) {
  const { t } = useI18n()
  const offers = offersByView(addonsOf(a), (addon) => a.state_by_addon.find((e) => e.addon === addon)?.remote_access,
    (addon) => displayNameOn(a, addon))
    .map(({ view, offers: through }) => ({ view, ...(through.find((o) => o.online) ?? through[0]) }))
  if (offers.length === 0) return null
  const allOffline = offers.every((o) => !o.online)
  return (
    <div className="row-remote-access">
      {offers.map(({ view, addon, displayName, online }) => {
        const shown = addonName(addon, displayName)
        const named = { view: t(`remoteAccess.${view}`), name: a.name, addon: shown }
        return (
          <button key={view} type="button" disabled={!online || opener.busy}
            aria-label={online ? t('assetList.openView', named) : t('assetList.viewOffline', named)}
            title={t('asset.through', { addon: shown })}
            onClick={() => void opener.open(a.id, addon, view)}>
            {t(`remoteAccess.${view}`)}
            {!online && !allOffline && <> · {t('remoteAccess.offline')}</>}
          </button>
        )
      })}
      {allOffline && <span className="muted">{t('remoteAccess.offline')}</span>}
    </div>
  )
}

const loadKinds = () => listAssetKinds()

/**
 * The search and the filters: by customer, then one of its sites, by kind and by add-on, and
 * retired assets, left out unless asked for. On a customer's page the customer is not a filter.
 */
function AssetFilterBar({ filters, pageCustomer, listed, customers, onFilters, onSignedOut }: {
  filters: AssetFilters
  /** The customer whose page the list is on, as the page read it last; null in the Assets section. */
  pageCustomer: CustomerDetail | null
  /** The assets listed now, whose add-ons the add-on filter offers. */
  listed: AssetWithState[] | null
  customers: Loaded<CustomerSummary[]>
  onFilters: (change: Partial<AssetFilters>) => void
  onSignedOut: () => void
}) {
  const { t } = useI18n()
  const kinds = useLoad<AssetKind[]>(loadKinds, onSignedOut)
  // A site is picked among the chosen customer's: site names are only unique within a customer. On
  // its page, among those the page read last, so that a site added or retired there is offered as such.
  const loadSites = useCallback(
    () => (filters.customer ? getCustomer(filters.customer).then((c) => c.sites) : Promise.resolve([])),
    [filters.customer])
  const loadedSites = useLoad<CustomerDetail['sites']>(loadSites, onSignedOut)
  const sites = pageCustomer ? pageCustomer.sites : loadedSites.data
  // Agents may not read the add-ons registered, which those who manage add-ons do: the add-ons
  // offered are those of the assets listed, and the one picked.
  const addons = [...new Set([
    ...(listed ?? []).flatMap(addonsOf),
    ...(filters.addon ? [filters.addon] : []),
  ])].sort()
  // Each as the assets listed name it.
  const displayNames = new Map((listed ?? []).flatMap((a) =>
    addonsOf(a).map((addon) => [addon, displayNameOn(a, addon)] as const)))

  // The search field keeps what is typed; the address follows once typing pauses.
  const searchField = useRef<HTMLInputElement>(null)
  const [text, setText] = useState(filters.q)
  const [shownQ, setShownQ] = useState(filters.q)
  if (filters.q !== shownQ) {
    // The address changed from elsewhere (reset, back button): show what it asks for.
    setShownQ(filters.q)
    if (filters.q !== text.trim()) setText(filters.q)
  }
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined)
  useEffect(() => () => clearTimeout(timer.current), [])
  function search(value: string) {
    setText(value)
    clearTimeout(timer.current)
    timer.current = setTimeout(() => onFilters({ q: value.trim() }), searchDelay)
  }

  const activeSites = sites?.filter((s) => !s.retired_at) ?? []
  const retiredSites = sites?.filter((s) => s.retired_at) ?? []
  const knownSite = !filters.site || sites?.some((s) => s.id === filters.site)
  const knownKind = !filters.kind || kinds.data?.some((k) => k.id === filters.kind)
  const isDefault = assetsHref(filters) === assetsHref(defaultAssetFilters)

  return (
    <form className="filter-row" role="search" aria-label={t('assetList.filters')}
      onSubmit={(e) => {
        e.preventDefault()
        clearTimeout(timer.current)
        onFilters({ q: text.trim() })
      }}>
      <input ref={searchField} type="search" aria-label={t('filters.search')} value={text}
        placeholder={t('assetList.searchPlaceholder')} onChange={(e) => search(e.target.value)} />
      {!pageCustomer && (
        <CompactSelect label={t('filters.customer')} value={filters.customer}
          onChange={(customer) => onFilters({ customer, site: '' })}>
          <option value="">{t('assetList.allCustomers')}</option>
          <CustomerOptions list={customers.data} chosen={filters.customer} unknown={filters.customer} />
        </CompactSelect>
      )}
      {(pageCustomer || filters.customer || filters.site) && (
        <CompactSelect label={t('filters.site')} value={filters.site} onChange={(site) => onFilters({ site })}>
          <option value="">{t('assetList.allSites')}</option>
          {activeSites.map((s) => <option key={s.id} value={s.id}>{s.name}</option>)}
          {retiredSites.length > 0 && (
            <optgroup label={t('filters.retiredSites')}>
              {retiredSites.map((s) => <option key={s.id} value={s.id}>{s.name}</option>)}
            </optgroup>
          )}
          {!knownSite && sites && <option value={filters.site}>{filters.site}</option>}
        </CompactSelect>
      )}
      <CompactSelect label={t('assets.kind')} value={filters.kind} onChange={(kind) => onFilters({ kind })}>
        <option value="">{t('assetList.allKinds')}</option>
        {kinds.data?.map((k) => <option key={k.id} value={k.id}>{k.name}</option>)}
        {!knownKind && kinds.data && <option value={filters.kind}>{filters.kind}</option>}
      </CompactSelect>
      <CompactSelect label={t('assetList.addon')} value={filters.addon} onChange={(addon) => onFilters({ addon })}>
        <option value="">{t('assetList.allAddons')}</option>
        {addons.map((addon) => (
          <option key={addon} value={addon}>{addonName(addon, displayNames.get(addon) ?? null)}</option>
        ))}
      </CompactSelect>
      <label className="check">
        <input type="checkbox" checked={filters.retired}
          onChange={(e) => onFilters({ retired: e.target.checked })} />
        {t('assetList.retiredToo')}
      </label>
      {!isDefault && (
        <button type="button" className="quiet" onClick={() => {
          clearTimeout(timer.current)
          setText('')
          onFilters(defaultAssetFilters)
          // The button goes with the filters: the keyboard stays among them.
          searchField.current?.focus()
        }}>{t('filters.reset')}</button>
      )}
      {/* What the filters could not load, under them. */}
      <Problem error={customers.error} />
      <Problem error={loadedSites.error} />
      <Problem error={kinds.error} />
    </form>
  )
}
