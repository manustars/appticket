import { useCallback, useRef, useState, type FormEvent } from 'react'
import {
  createService,
  getService,
  listCustomerAssets,
  listCustomers,
  listServices,
  retireService,
  runOnAsset,
  startUsingService,
  stopRunningOnAsset,
  stopUsingService,
  updateService,
  type Asset,
  type ServiceDetail,
} from './api/client'
import { Card } from './Card'
import { useI18n } from './i18n/context'
import { PageHead } from './PageHead'
import { Problem } from './Problem'
import { customerHref, go, serviceHref, servicesHref } from './route'
import { canInstallationWide, useSession } from './session'
import { Tag } from './Tag'
import { useAction, useLoad } from './useAction'

const loadServices = () => listServices()
const loadCustomers = () => listCustomers()

export function Services({ onSignedOut }: { onSignedOut: () => void }) {
  const { t, formatNumber } = useI18n()
  const services = useLoad(loadServices, onSignedOut)
  // Adding a service, which all customers share, belongs to the whole installation.
  const canManage = canInstallationWide(useSession(), 'catalog.manage')
  // The form that adds a service opens from the page's action, above the list, and closing it
  // gives the keyboard back to the action.
  const [adding, setAdding] = useState(false)
  const addButton = useRef<HTMLButtonElement>(null)
  function close() {
    setAdding(false)
    addButton.current?.focus()
  }
  return (
    <div className="page">
      <PageHead title={t('services.title')} line={t('services.line')}
        actions={canManage && (
          <button ref={addButton} type="button" className="primary" aria-expanded={adding}
            onClick={() => setAdding(!adding)}>
            {t('services.add')}
          </button>
        )} />
      <Problem error={services.error} />
      {canManage && adding && <AddService onCancel={close} onSignedOut={onSignedOut} />}
      {services.data && (
        <Card>
          {services.data.length === 0 ? (
            <p className="empty">
              {canManage ? t('services.emptyAdd', { action: t('services.add') }) : t('services.empty')}
            </p>
          ) : (
            <table className="data opening">
              <thead>
                <tr>
                  <th>{t('services.name')}</th><th>{t('services.description')}</th>
                  <th className="figure">{t('services.customers')}</th>
                </tr>
              </thead>
              <tbody>
                {services.data.map((s) => (
                  // The name is the link; the rest of the row is a larger target for the mouse.
                  <tr key={s.id} className={s.retired_at ? 'retired' : ''} onClick={() => go(serviceHref(s.id))}>
                    <td>
                      <a href={serviceHref(s.id)}>{s.name}</a>
                      {s.retired_at && <> <Tag tone="ended">{t('marker.retired')}</Tag></>}
                    </td>
                    <td className="wrap">{s.description || <span className="muted">—</span>}</td>
                    <td className="figure">{formatNumber(s.customers)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </Card>
      )}
    </div>
  )
}

function AddService({ onCancel, onSignedOut }: { onCancel: () => void; onSignedOut: () => void }) {
  const { t } = useI18n()
  const action = useAction(onSignedOut)
  const [name, setName] = useState('')
  const [description, setDescription] = useState('')

  function submit(event: FormEvent) {
    event.preventDefault()
    if (!name.trim()) return
    let created = ''
    void action.run(async () => {
      created = await createService(name.trim(), description.trim())
    }).then((ok) => { if (ok) go(serviceHref(created)) })
  }

  return (
    <Card title={t('services.add')}>
      <form className="inline-form" onSubmit={submit}>
        <label>
          {t('services.name')}
          <input required value={name} autoFocus onChange={(e) => setName(e.target.value)} />
        </label>
        <label className="wide">
          {t('services.description')}
          <input value={description} onChange={(e) => setDescription(e.target.value)} />
        </label>
        <button type="submit" disabled={action.busy || !name.trim()}>{t('services.addSubmit')}</button>
        <button type="button" className="quiet" onClick={onCancel}>{t('action.cancel')}</button>
      </form>
      <p className="hint">{t('services.addHint')}</p>
      <Problem error={action.error} />
    </Card>
  )
}

export function ServicePage({ id, onSignedOut }: { id: string; onSignedOut: () => void }) {
  const { t, formatTime } = useI18n()
  const session = useSession()
  const load = useCallback(() => getService(id), [id])
  const service = useLoad(load, onSignedOut)

  const s = service.data
  if (!s) {
    return (
      <div className="page">
        <PageHead back={{ href: servicesHref, label: t('service.back') }} />
        <Problem error={service.error} />
      </div>
    )
  }
  // A retired service stays on its tickets but gets no new links. Services are part of the
  // catalog, linked to customers and assets by those who manage it, the core narrowing it to their
  // customers; the service itself, which all customers share, is changed only by those who also
  // have access to all customers.
  const retired = Boolean(s.retired_at)
  const linksReadOnly = retired || !session.can('catalog.manage')
  const serviceReadOnly = retired || !canInstallationWide(session, 'catalog.manage')
  return (
    <div className="page">
      <ServiceHeading service={s} readOnly={serviceReadOnly} onChanged={service.reload} onSignedOut={onSignedOut} />
      <Problem error={service.error} />
      {s.retired_at && <p className="notice">{t('service.retiredNotice', { date: formatTime(s.retired_at) })}</p>}
      <UsedBy service={s} readOnly={linksReadOnly} onChanged={service.reload} onSignedOut={onSignedOut} />
      <RunsOn service={s} readOnly={linksReadOnly} onChanged={service.reload} onSignedOut={onSignedOut} />
      {!serviceReadOnly && <Retire service={s} onChanged={service.reload} onSignedOut={onSignedOut} />}
    </div>
  )
}

interface PartProps {
  service: ServiceDetail
  readOnly: boolean
  onChanged: () => Promise<void>
  onSignedOut: () => void
}

/** The service's name in the page head and its description, and the form that changes them. */
function ServiceHeading({ service: s, readOnly, onChanged, onSignedOut }: PartProps) {
  const { t } = useI18n()
  const action = useAction(onSignedOut)
  // What is typed while editing; null when not editing.
  const [draft, setDraft] = useState<{ name: string; description: string } | null>(null)

  function submit(event: FormEvent) {
    event.preventDefault()
    if (!draft || !draft.name.trim()) return
    void action.run(() => updateService(s.id, draft.name.trim(), draft.description.trim())).then(async (ok) => {
      if (!ok) return
      await onChanged()
      setDraft(null)
    })
  }

  const head = (
    <PageHead back={{ href: servicesHref, label: t('service.back') }} title={s.name}
      line={s.retired_at ? <Tag tone="ended">{t('marker.retired')}</Tag> : null}
      actions={!readOnly && draft === null && (
        <button type="button" onClick={() => setDraft({ name: s.name, description: s.description })}>
          {t('action.edit')}
        </button>
      )} />
  )
  if (draft === null) {
    return (
      <>
        {head}
        {s.description && <p className="description">{s.description}</p>}
      </>
    )
  }
  return (
    <>
      {head}
      <Card title={t('service.editTitle', { name: s.name })}>
        <form className="inline-form service-edit" onSubmit={submit}>
          <label className="wide">
            {t('services.name')}
            <input required value={draft.name} autoFocus onChange={(e) => setDraft({ ...draft, name: e.target.value })} />
          </label>
          <label className="wide">
            {t('services.description')}
            <input value={draft.description} onChange={(e) => setDraft({ ...draft, description: e.target.value })} />
          </label>
          <button type="submit" disabled={action.busy || !draft.name.trim()}>{t('action.save')}</button>
          <button type="button" className="quiet" onClick={() => { setDraft(null); action.clear() }}>
            {t('action.cancel')}
          </button>
        </form>
        <Problem error={action.error} />
      </Card>
    </>
  )
}

function Retire({ service: s, onChanged, onSignedOut }: Omit<PartProps, 'readOnly'>) {
  const { t } = useI18n()
  const action = useAction(onSignedOut)

  function retire() {
    if (!window.confirm(t('service.confirmRetire', { name: s.name }))) return
    void action.run(() => retireService(s.id)).then(async (ok) => { if (ok) await onChanged() })
  }

  return (
    <Card className="danger-zone">
      <div className="danger-row">
        <p className="hint">{t('service.retireHint')}</p>
        <button type="button" className="danger" disabled={action.busy} onClick={retire}>
          {t('service.retire')}
        </button>
      </div>
      <Problem error={action.error} />
    </Card>
  )
}

function UsedBy({ service: s, readOnly, onChanged, onSignedOut }: PartProps) {
  const { t } = useI18n()
  const customers = useLoad(loadCustomers, onSignedOut)
  const action = useAction(onSignedOut)
  const [customerId, setCustomerId] = useState('')
  const candidates = customers.data?.filter((c) => !s.used_by.some((u) => u.id === c.id)) ?? []

  function add(event: FormEvent) {
    event.preventDefault()
    if (!customerId) return
    void action.run(() => startUsingService(s.id, customerId)).then(async (ok) => {
      if (!ok) return
      setCustomerId('')
      await onChanged()
    })
  }

  function remove(customer: string) {
    void action.run(() => stopUsingService(s.id, customer)).then(async (ok) => { if (ok) await onChanged() })
  }

  return (
    <Card title={t('service.usedBy')}>
      {s.used_by.length === 0 ? (
        // The help desk's own organization uses every service, so only a limited agent sees none.
        <p className="empty">
          {t('service.usedByEmpty')}{!readOnly && ` ${t('service.usedByAdd', { action: t('service.addCustomer') })}`}
        </p>
      ) : (
        <ul className="items">
          {s.used_by.map((c) => (
            <li key={c.id}>
              <a href={customerHref(c.id, 'services')}>{c.name}</a>
              {c.is_help_desk && <> <Tag>{t('marker.helpDesk')}</Tag></>}
              {/* The help desk's own organization uses every service, always. */}
              {!readOnly && !c.is_help_desk && (
                <button type="button" className="link danger" disabled={action.busy}
                  aria-label={t('service.removeCustomer', { name: c.name })} onClick={() => remove(c.id)}>
                  {t('action.remove')}
                </button>
              )}
            </li>
          ))}
        </ul>
      )}
      {!readOnly && (
        <form className="inline-form" onSubmit={add}>
          <label>
            {t('service.customer')}
            <select value={customerId} disabled={!customers.data || candidates.length === 0}
              onChange={(e) => setCustomerId(e.target.value)}>
              <option value="">
                {!customers.data ? t('customer.loading')
                  : candidates.length === 0 ? t('service.everyCustomer') : t('customer.choose')}
              </option>
              {candidates.map((c) => <option key={c.id} value={c.id}>{c.name}</option>)}
            </select>
          </label>
          <button type="submit" disabled={action.busy || !customerId}>{t('service.addCustomer')}</button>
        </form>
      )}
      <Problem error={customers.error ?? action.error} />
    </Card>
  )
}

function RunsOn({ service: s, readOnly, onChanged, onSignedOut }: PartProps) {
  const { allCustomers } = useSession()
  const { t, formatTime } = useI18n()
  const customers = useLoad(loadCustomers, onSignedOut)
  const action = useAction(onSignedOut)
  const [customerId, setCustomerId] = useState('')
  const [assetId, setAssetId] = useState('')
  const loadAssets = useCallback(
    (): Promise<Asset[]> => (customerId ? listCustomerAssets(customerId) : Promise.resolve([])),
    [customerId])
  const assets = useLoad(loadAssets, onSignedOut)
  const candidates = customerId
    ? assets.data?.filter((a) => a.customer_id === customerId && !a.retired_at
      && !s.runs_on.some((r) => r.id === a.id)) ?? []
    : []

  function link(event: FormEvent) {
    event.preventDefault()
    if (!assetId) return
    void action.run(() => runOnAsset(s.id, assetId)).then(async (ok) => {
      if (!ok) return
      setAssetId('')
      await onChanged()
    })
  }

  function unlink(asset: string) {
    void action.run(() => stopRunningOnAsset(s.id, asset)).then(async (ok) => { if (ok) await onChanged() })
  }

  return (
    <Card title={t('service.runsOn')}>
      <p className="hint">{t('service.runsOnHint')}</p>
      {s.runs_on.length === 0 ? (
        <p className="empty">
          {t(allCustomers ? 'service.runsOnEmpty' : 'service.runsOnEmptyLimited')}
          {!readOnly && ` ${t('service.runsOnLink', { action: t('service.linkAsset') })}`}
        </p>
      ) : (
        <table className="data">
          <thead>
            <tr>
              <th>{t('assets.kind')}</th><th>{t('assets.name')}</th><th>{t('service.owner')}</th>
              <th><span className="visually-hidden">{t('table.actions')}</span></th>
            </tr>
          </thead>
          <tbody>
            {s.runs_on.map((a) => (
              <tr key={a.id} className={a.retired_at ? 'retired' : ''}>
                <td>{a.kind}</td>
                <td>
                  {a.name}
                  {a.retired_at && (
                    <> <Tag tone="ended">{t('assets.retired', { date: formatTime(a.retired_at) })}</Tag></>
                  )}
                </td>
                <td><a href={customerHref(a.customer_id)}>{a.customer_name}</a></td>
                <td className="row-actions">
                  {!readOnly && (
                    <button type="button" className="link danger" disabled={action.busy}
                      aria-label={t('links.unlinkNamed', { name: a.name })} onClick={() => unlink(a.id)}>
                      {t('action.unlink')}
                    </button>
                  )}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      {!readOnly && (
        <form className="inline-form" onSubmit={link}>
          <label>
            {t('service.customer')}
            <select value={customerId} disabled={!customers.data}
              onChange={(e) => { setCustomerId(e.target.value); setAssetId('') }}>
              <option value="">{customers.data ? t('customer.choose') : t('customer.loading')}</option>
              {customers.data?.map((c) => (
                <option key={c.id} value={c.id}>{c.is_help_desk ? t('customer.helpDesk', { name: c.name }) : c.name}</option>
              ))}
            </select>
          </label>
          <label>
            {t('service.asset')}
            <select value={assetId} disabled={!customerId || candidates.length === 0}
              onChange={(e) => setAssetId(e.target.value)}>
              <option value="">
                {!customerId ? t('service.chooseCustomerFirst')
                  : candidates.length === 0 ? t('service.noAssets') : t('asset.choose')}
              </option>
              {candidates.map((a) => <option key={a.id} value={a.id}>{a.name} ({a.kind})</option>)}
            </select>
          </label>
          <button type="submit" disabled={action.busy || !assetId}>{t('service.linkAsset')}</button>
        </form>
      )}
      <Problem error={customers.error ?? assets.error ?? action.error} />
    </Card>
  )
}
