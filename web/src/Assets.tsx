// A customer's assets, with their serial number, hardware UUID, site and holder, and where each is:
// an asset whose kind moves with its holder is at its holder's site while it has a holder; any
// other asset is at its own site.
import { useCallback, useEffect, useId, useRef, useState, type FormEvent, type Ref } from 'react'
import {
  acceptAssetLinkProposal,
  createAsset,
  discardAssetLinkProposal,
  listAssetKinds,
  listAssetLinkProposals,
  type Asset,
  type AssetLinkProposal,
  type CustomerDetail,
} from './api/client'
import { addonName } from './addon'
import { CustomerAssetList, type AssetListHandle } from './AssetList'
import { Card } from './Card'
import { useI18n } from './i18n/context'
import type { I18n } from './i18n/translate'
import { Problem } from './Problem'
import { adminHref, assetHref } from './route'
import { canInstallationWide, useSession } from './session'
import { Tag } from './Tag'
import { useAction, useLoad } from './useAction'

const none = <span className="muted">—</span>

/**
 * The hardware UUID its source supplied, under its serial number, for agents to compare with what
 * the add-ons' systems show. Nobody types it: an asset entered by hand has none. Under the serial
 * number rather than in a column of its own, so that its 36 characters do not squeeze the holder.
 */
const hardwareUuid = (a: Asset) =>
  a.hardware_uuid && <span className="hardware-uuid">{a.hardware_uuid}</span>

/** The heading of the serial numbers, with the hardware UUIDs under them. */
function SerialNumberHeading() {
  const { t } = useI18n()
  return (
    <th>
      {t('assets.serialNumber')}
      <span className="hardware-uuid-heading">{t('assets.hardwareUuid')}</span>
    </th>
  )
}

/** The site the asset is at, following its kind, and whether that is its holder's. */
export function WhereItIs({ asset: a }: { asset: Asset }) {
  const { t } = useI18n()
  return (
    <>
      {a.at_site?.name ?? none}
      {a.moves_with_holder && a.holder && <span className="muted"> · {t('assets.withHolder')}</span>}
    </>
  )
}

/**
 * The add-on an asset comes from, when one supplies it, and the other add-ons linked to it, each
 * with its reference there.
 */
export function AssetSource({ asset: a }: { asset: Asset }) {
  const { t } = useI18n()
  return (
    <>
      {a.source_addon && (
        <>
          {' '}
          <Tag title={a.reference ?? undefined}>
            {t('assets.fromAddon', { addon: addonName(a.source_addon, a.source_addon_display_name) })}
          </Tag>
        </>
      )}
      {a.linked_addons.map((l) => (
        <span key={l.addon}>
          {' '}
          <Tag title={l.reference}>
            {t('assets.linkedAddon', { addon: addonName(l.addon, l.addon_display_name ?? null) })}
          </Tag>
        </span>
      ))}
    </>
  )
}

/** The assets a requester holds, as their page lists them. */
export function HeldAssets({ assets, settable }: {
  assets: Asset[]
  /** The agent can make the requester the holder of an asset. */
  settable: boolean
}) {
  const { t } = useI18n()
  if (assets.length === 0) return <p className="empty">{t(settable ? 'assets.noneHeldSet' : 'assets.noneHeld')}</p>
  return (
    <table className="data">
      <thead>
        <tr>
          <th>{t('assets.kind')}</th><th>{t('assets.name')}</th>
          <SerialNumberHeading /><th>{t('assets.whereItIs')}</th>
        </tr>
      </thead>
      <tbody>
        {assets.map((a) => (
          <tr key={a.id}>
            <td>{a.kind}</td>
            <td><a href={assetHref(a.id)}>{a.name}</a><AssetSource asset={a} /></td>
            <td>{a.serial_number ?? none}{hardwareUuid(a)}</td>
            <td><WhereItIs asset={a} /></td>
          </tr>
        ))}
      </tbody>
    </table>
  )
}

const loadKinds = () => listAssetKinds()

interface Props {
  customer: CustomerDetail
  readOnly: boolean
  onSignedOut: () => void
}

/**
 * What a link proposal says of what the two assets have in common, for each value of `matched_by`:
 * one the core adds fails type-checking here until it is given its words.
 */
const sameAs: Record<
  AssetLinkProposal['matched_by'],
  (t: I18n['t'], p: AssetLinkProposal) => string
> = {
  hardware_uuid: (t) => t('assets.sameHardwareUuid'),
  serial_number: (t, p) => t('assets.sameSerialNumber', { serialNumber: p.serial_number ?? '' }),
  name: (t) => t('assets.sameName'),
}

/**
 * The open link proposals on the customer's assets, or on one asset on its page: an add-on would
 * create an asset with the same hardware UUID, serial number or name as one the customer has, and
 * the core asked the agents instead; one passed on by linking the asset it matched into another by
 * hand says which asset that was. Every agent sees them; those who manage the catalog accept
 * them, linking the add-on to that asset, or discard them, and the add-on then creates its own
 * asset. A proposal whose hardware UUIDs differ by now, as either changed since it was recorded,
 * says so and is only discarded: those are two machines.
 */
function LinkProposals({ proposals, readOnly, inCard, list, busy, onAccept, onDiscard }: {
  proposals: AssetLinkProposal[]
  readOnly: boolean
  inCard: boolean
  list: Ref<HTMLUListElement>
  busy: boolean
  onAccept: (p: AssetLinkProposal) => void
  onDiscard: (p: AssetLinkProposal) => void
}) {
  const { t, rich } = useI18n()
  const id = useId()
  if (proposals.length === 0) return null
  const content = (
    <>
      <p className="hint">{t('assets.linkProposalsHint')}</p>
      <ul className="proposal-list" ref={list}>
        {proposals.map((p) => {
          // Two hardware UUIDs that both exist and differ are two machines: the core refuses to
          // accept such a proposal, which can only be discarded.
          const twoMachines = p.hardware_uuid && p.asset_hardware_uuid
            && p.hardware_uuid !== p.asset_hardware_uuid
            ? { sent: p.hardware_uuid, current: p.asset_hardware_uuid }
            : null
          const addon = addonName(p.addon, p.addon_display_name)
          return (
            <li key={p.id} className="proposal">
              <span>
                {rich('assets.linkProposal', {
                  addon,
                  name: p.name,
                  reference: p.reference,
                  asset: p.asset_name,
                  strong: (inner) => <strong>{inner}</strong>,
                })}
                {' '}
                <span className="muted">
                  · {p.matched_asset
                    ? t('assets.sameAsMatched', { same: sameAs[p.matched_by](t, p), asset: p.matched_asset.name })
                    : sameAs[p.matched_by](t, p)}
                </span>
              </span>
              {twoMachines && (
                <p className="warning" role="note">
                  {t('assets.hardwareUuidsDiffer', {
                    addon,
                    sent: twoMachines.sent,
                    asset: p.asset_name,
                    current: twoMachines.current,
                  })}
                </p>
              )}
              {!readOnly && (
                <div className="proposal-actions">
                  {!twoMachines && (
                    <button type="button" disabled={busy}
                      aria-label={t('assets.acceptLinkNamed', { name: p.name })}
                      onClick={() => onAccept(p)}>
                      {t('assets.acceptLink')}
                    </button>
                  )}
                  <button type="button" className="quiet" disabled={busy}
                    aria-label={t('assets.discardLinkNamed', { name: p.name })}
                    onClick={() => onDiscard(p)}>
                    {t('assets.discardLink')}
                  </button>
                </div>
              )}
            </li>
          )
        })}
      </ul>
    </>
  )
  if (!inCard) return <Card title={t('assets.linkProposals')} className="link-proposals">{content}</Card>
  return (
    <section className="link-proposals" aria-labelledby={`${id}-title`}>
      <h3 id={`${id}-title`}>{t('assets.linkProposals')}</h3>
      {content}
    </section>
  )
}

/**
 * Link proposals with what accepting and discarding them does: a card of the asset's page or,
 * `inCard`, a part of the card of the customer's assets. Each asks for confirmation, then the
 * core; its refusal shows under them. `onAccepted` reads again what accepting changed (the
 * proposals and the asset now linked), `onDiscarded` the proposals. Once the one decided is gone
 * the keyboard, if it was left nowhere, goes to the next one, or where `onNoneLeft` sends it.
 */
export function DecidedLinkProposals({ proposals, readOnly, inCard = false, onAccepted, onDiscarded, onNoneLeft, onSignedOut }: {
  proposals: AssetLinkProposal[]
  readOnly: boolean
  inCard?: boolean
  onAccepted: () => Promise<unknown>
  onDiscarded: () => Promise<unknown>
  onNoneLeft?: () => void
  onSignedOut: () => void
}) {
  const { t } = useI18n()
  const action = useAction(onSignedOut)
  const list = useRef<HTMLUListElement>(null)
  /** The proposal decided here and its place, until it is gone. */
  const decided = useRef<{ id: string; at: number } | null>(null)
  useEffect(() => {
    const gone = decided.current
    if (!gone || proposals.some((p) => p.id === gone.id)) return
    decided.current = null
    if (document.activeElement !== document.body) return
    if (proposals.length === 0) onNoneLeft?.()
    else list.current?.children[Math.min(gone.at, proposals.length - 1)]?.querySelector('button')?.focus()
  })

  function decide(p: AssetLinkProposal, change: () => Promise<void>, onDecided: () => Promise<unknown>) {
    void action.run(change).then(async (ok) => {
      if (!ok) return
      decided.current = { id: p.id, at: proposals.findIndex((one) => one.id === p.id) }
      await onDecided()
    })
  }

  function accept(p: AssetLinkProposal) {
    if (!window.confirm(t('assets.confirmAcceptLink', { addon: addonName(p.addon, p.addon_display_name), asset: p.asset_name, reference: p.reference }))) return
    decide(p, () => acceptAssetLinkProposal(p.id), onAccepted)
  }

  function discard(p: AssetLinkProposal) {
    if (!window.confirm(t('assets.confirmDiscardLink', { addon: addonName(p.addon, p.addon_display_name), name: p.name, asset: p.asset_name }))) return
    decide(p, () => discardAssetLinkProposal(p.id), onDiscarded)
  }

  return (
    <>
      <LinkProposals proposals={proposals} readOnly={readOnly} inCard={inCard} list={list} busy={action.busy} onAccept={accept} onDiscard={discard} />
      <Problem error={action.error} />
    </>
  )
}

/**
 * The customer's assets: the asset list of the Assets section for this customer alone, with its
 * link proposals on top, and added by those who manage the catalog; each asset is corrected and
 * retired on its own page.
 */
export function CustomerAssets({ customer: c, readOnly, onSignedOut }: Props) {
  const { t, rich } = useI18n()
  // Asset kinds are added in the administration, which needs access to all customers.
  const addsKinds = canInstallationWide(useSession(), 'catalog.manage')
  // Asked again after an asset is added or linked here.
  const list = useRef<AssetListHandle>(null)
  const title = useRef<HTMLHeadingElement>(null)
  const loadProposals = useCallback(() => listAssetLinkProposals(c.id), [c])
  const proposals = useLoad(loadProposals, onSignedOut)
  const kinds = useLoad(loadKinds, onSignedOut)
  const action = useAction(onSignedOut)
  const [kind, setKind] = useState('')
  const [name, setName] = useState('')
  const [serialNumber, setSerialNumber] = useState('')
  const [siteId, setSiteId] = useState('')
  const id = useId()
  // An asset is put only at an active site.
  const sites = c.sites.filter((s) => !s.retired_at)

  function add(event: FormEvent) {
    event.preventDefault()
    if (!kind || !name.trim()) return
    const fields = {
      kind_id: kind,
      name: name.trim(),
      serial_number: serialNumber.trim() || null,
      site_id: siteId || null,
    }
    void action.run(() => createAsset(c.id, fields)).then(async (ok) => {
      if (!ok) return
      setKind('')
      setName('')
      setSerialNumber('')
      setSiteId('')
      await list.current?.reload()
    })
  }

  const kindOptions = kinds.data?.map((k) => <option key={k.id} value={k.id}>{k.name}</option>)

  return (
    <section className="card" aria-labelledby={`${id}-title`}>
      {/* A card written by hand: its title shares a row with the count of assets, which the list
          knows. Above the list's count boxes: the card's title, its hint, what the card could not
          load, and the link proposals. */}
      <CustomerAssetList ref={list} customer={c} onSignedOut={onSignedOut} above={(assets) => (
        <>
          <div className="title-row">
            <h2 id={`${id}-title`} ref={title} tabIndex={-1}>{t('assets.title')}</h2>
            {assets && <span className="muted">{t('assetList.assetCount', { count: assets.length })}</span>}
          </div>
          <p className="hint">{t('assets.hint')}</p>
          <Problem error={proposals.error} />
          <Problem error={kinds.error} />
          {proposals.data && (
            // Accepting links an add-on to one of the assets listed: what it says shows in the list.
            <DecidedLinkProposals proposals={proposals.data} readOnly={readOnly} inCard
              onAccepted={() => Promise.all([proposals.reload(), list.current?.reload()])}
              onDiscarded={proposals.reload} onNoneLeft={() => title.current?.focus()} onSignedOut={onSignedOut} />
          )}
        </>
      )} />
      {!readOnly && kinds.data?.length === 0 && (
        <p className="hint">
          {addsKinds
            ? rich('assets.noKinds', { link: (inner) => <a href={adminHref('kinds')}>{inner}</a> })
            : t('assets.noKindsAddedByOthers')}
        </p>
      )}
      {!readOnly && (
        <form className="inline-form" onSubmit={add}>
          <label>
            {t('assets.kind')}
            <select required value={kind} onChange={(e) => setKind(e.target.value)}>
              <option value="" disabled>{t('assets.chooseKind')}</option>
              {kindOptions}
            </select>
          </label>
          <label>
            {t('assets.name')}
            <input required value={name} onChange={(e) => setName(e.target.value)} />
          </label>
          <label>
            {t('assets.serialNumber')}
            <input value={serialNumber} onChange={(e) => setSerialNumber(e.target.value)} />
          </label>
          <label>
            {t('assets.ownSite')}
            <select value={siteId} onChange={(e) => setSiteId(e.target.value)}>
              <option value="">{t('assets.noSite')}</option>
              {sites.map((s) => <option key={s.id} value={s.id}>{s.name}</option>)}
            </select>
          </label>
          <button type="submit" disabled={action.busy || !kind || !name.trim()}>{t('assets.add')}</button>
        </form>
      )}
      <Problem error={action.error} />
    </section>
  )
}
