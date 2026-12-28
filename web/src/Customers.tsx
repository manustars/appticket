import { useCallback, useId, useMemo, useRef, useState, type FormEvent } from 'react'
import {
  addDomain,
  addExternalReference,
  addRequester,
  addSite,
  bringBackCustomer,
  createCustomer,
  getCustomer,
  listAllCustomers,
  listCustomerAssets,
  listCustomerServices,
  listExternalSystems,
  listNameLists,
  listServices,
  markKeyRequester,
  offboardCustomer,
  removeDomain,
  removeExternalReference,
  retireSite,
  startUsingService,
  stopUsingService,
  unmarkKeyRequester,
  updateCustomer,
  updateSite,
  type CustomerDetail,
  type NameList,
} from './api/client'
import { addonName } from './addon'
import { CustomerAssets } from './Assets'
import { Card } from './Card'
import { countries, countryName } from './countries'
import { CustomerSla } from './CustomerSla'
import { useI18n } from './i18n/context'
import type { Key } from './i18n/catalog'
import { DepartedMarker } from './DepartedMarker'
import { PageHead } from './PageHead'
import { Problem } from './Problem'
import { breakAfterAt, requesterLabel } from './people'
import {
  customerHref, customersHref, customerTabs, defaultFilters, go, importHref, requesterHref, serviceHref, ticketsHref,
  type CustomerTab,
} from './route'
import { canInstallationWide, useSession } from './session'
import { Tabs } from './Tabs'
import { Tag } from './Tag'
import { useAction, useLoad } from './useAction'
import { customerSlaWords } from './slaWords'
import { usePoll } from './usePoll'

/** Domains typed into one box, separated by spaces, commas or semicolons. */
const splitDomains = (text: string) => text.split(/[\s,;]+/).filter(Boolean)

const loadAll = () => listAllCustomers()
const loadServices = () => listServices()

export function Customers({ onSignedOut }: { onSignedOut: () => void }) {
  const { t, formatNumber } = useI18n()
  const customers = useLoad(loadAll, onSignedOut)
  // Adding, importing, offboarding and bringing back customers belong to the whole installation.
  const session = useSession()
  const canAdd = canInstallationWide(session, 'customers.manage')
  // The form that adds a customer opens from the page's action, above the list, and closing it
  // gives the keyboard back to the action.
  const [adding, setAdding] = useState(false)
  const addButton = useRef<HTMLButtonElement>(null)
  function closeForm() {
    setAdding(false)
    addButton.current?.focus()
  }
  return (
    <div className="page">
      <PageHead title={t('customers.title')}
        line={customers.data && t('customers.count', { count: customers.data.length })}
        actions={canAdd && (
          <>
            <a href={importHref}>{t('customers.import')}</a>
            <button ref={addButton} type="button" className="primary" aria-expanded={adding}
              onClick={() => setAdding(!adding)}>
              {t('customers.add')}
            </button>
          </>
        )} />
      <Problem error={customers.error} />
      {canAdd && adding && <AddCustomer onCancel={closeForm} onSignedOut={onSignedOut} />}
      {customers.data && (
        <Card>
          {customers.data.length === 0 ? (
            <p className="empty">
              {canAdd ? t('customers.emptyAdd', { add: t('customers.add'), import: t('customers.import') })
                : t(session.allCustomers ? 'customers.empty' : 'customers.emptyLimited')}
            </p>
          ) : (
            <table className="data opening">
              <thead>
                <tr>
                  <th>{t('customers.name')}</th><th>{t('customers.domains')}</th>
                  <th>{t('customers.sla')}</th>
                  <th className="figure">{t('customers.requesters')}</th>
                  <th className="figure">{t('customers.activeTickets')}</th>
                </tr>
              </thead>
              <tbody>
                {customers.data.map((c) => (
                  // The name is the link; the rest of the row is a larger target for the mouse.
                  <tr key={c.id} className={c.offboarded_at ? 'offboarded' : ''} onClick={() => go(customerHref(c.id))}>
                    <td>
                      <a href={customerHref(c.id)}>{c.name}</a>
                      {c.is_help_desk && <> <Tag>{t('marker.helpDesk')}</Tag></>}
                      {c.offboarded_at && <> <Tag tone="ended">{t('marker.offboarded')}</Tag></>}
                    </td>
                    <td className="wrap">{c.domains.length ? c.domains.join(', ') : <span className="muted">—</span>}</td>
                    <td className="wrap">
                      <span className={c.sla.name === null ? 'muted' : undefined}>{customerSlaWords(c.sla, t)}</span>
                      {c.sla.retired && <> <Tag tone="ended">{t('marker.retired')}</Tag></>}
                    </td>
                    <td className="figure">{formatNumber(c.requesters)}</td>
                    <td className="figure">{formatNumber(c.active_tickets)}</td>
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

function AddCustomer({ onCancel, onSignedOut }: { onCancel: () => void; onSignedOut: () => void }) {
  const { t } = useI18n()
  const action = useAction(onSignedOut)
  const [name, setName] = useState('')
  const [domains, setDomains] = useState('')
  const id = useId()

  function submit(event: FormEvent) {
    event.preventDefault()
    if (!name.trim()) return
    let created = ''
    void action.run(async () => {
      created = await createCustomer(name.trim(), splitDomains(domains))
    }).then((ok) => { if (ok) go(customerHref(created)) })
  }

  return (
    <Card title={t('customers.add')}>
      <form className="inline-form" onSubmit={submit}>
        <label>
          {t('customers.newName')}
          <input required value={name} autoFocus onChange={(e) => setName(e.target.value)} />
        </label>
        <label className="wide">
          {t('customers.newDomains')}
          <input value={domains} aria-describedby={`${id}-hint`} placeholder={t('customer.domainPlaceholder')}
            onChange={(e) => setDomains(e.target.value)} />
        </label>
        <button type="submit" disabled={action.busy || !name.trim()}>{t('customers.addSubmit')}</button>
        <button type="button" className="quiet" onClick={onCancel}>{t('action.cancel')}</button>
      </form>
      <p className="hint" id={`${id}-hint`}>{t('customers.newDomainsHint')}</p>
      <Problem error={action.error} />
    </Card>
  )
}

interface PageProps {
  id: string
  /** The tab the address names; null for the first one, Details. */
  tab: CustomerTab | null
  /** Called after a change, so the lists follow it. */
  onChanged: () => void
  onSignedOut: () => void
}

/** The name of each tab, by its id. */
const tabLabel = {
  details: 'customer.tab.details',
  'sites-and-requesters': 'customer.tab.sitesAndRequesters',
  assets: 'customer.tab.assets',
  services: 'customer.tab.services',
  sla: 'customer.tab.sla',
} as const satisfies Record<CustomerTab, Key>

export function CustomerPage({ id, tab: named, onChanged, onSignedOut }: PageProps) {
  const { t, rich, formatTime } = useI18n()
  const session = useSession()
  const { can } = session
  const load = useCallback(() => getCustomer(id), [id])
  const customer = useLoad(load, onSignedOut)
  const { reload } = customer
  const changed = useCallback(async () => {
    await reload()
    onChanged()
  }, [reload, onChanged])

  const c = customer.data
  if (!c) {
    return (
      <div className="page">
        <PageHead back={{ href: customersHref, label: t('customer.back') }} />
        <Problem error={customer.error} />
      </div>
    )
  }
  // An offboarded customer's history stays as it was: nothing on this page changes it, until those
  // who manage customers bring it back. Otherwise the customer itself is changed by those who
  // manage customers, its assets and the services it uses by those who manage the catalog.
  const offboarded = Boolean(c.offboarded_at)
  const readOnly = offboarded || !can('customers.manage')
  const catalogReadOnly = offboarded || !can('catalog.manage')
  // Offboarding and bringing back belong to the whole installation.
  const offboards = canInstallationWide(session, 'customers.manage')
  // An address without a tab, as every link to the page had before the tabs, shows the first.
  const shown = named ?? 'details'
  const partProps = { customer: c, readOnly, onChanged: changed, onSignedOut }
  return (
    <div className="page customer-page">
      <PageHead back={{ href: customersHref, label: t('customer.back') }} title={c.name}
        line={<>
          {c.is_help_desk && <Tag>{t('marker.helpDesk')}</Tag>}
          {c.offboarded_at && <Tag tone="ended">{t('marker.offboarded')}</Tag>}
          {/* One piece of the line, so that the message decides what stands between the counts. */}
          <span>
            {rich('customer.countLine', {
              tickets: t('customer.activeTicketCount', { count: c.active_tickets }),
              requesters: t('customer.requesterCount', { count: c.requesters }),
              link: (inner) => <a href={ticketsHref({ ...defaultFilters, customer: c.id })}>{inner}</a>,
            })}
          </span>
        </>} />
      <Problem error={customer.error} />
      {/* What is said of the customer as a whole stays above the tabs, whichever is shown. */}
      {c.offboarded_at && (
        <p className="notice">{t('customer.offboardedNotice', { date: formatTime(c.offboarded_at) })}</p>
      )}
      {offboarded && offboards && (
        <BringBack customer={c} onChanged={changed} onSignedOut={onSignedOut} />
      )}
      <Tabs label={c.name}
        tabs={customerTabs.map((tab) => ({ href: customerHref(c.id, tab), label: t(tabLabel[tab]), current: tab === shown }))} />
      {/* Every part stays while the page is open, as when they were one under the other: what is
          typed in a form, or the details being edited, is still there after a look at another
          tab. Those not shown are hidden, out of sight and of the keyboard's way. */}
      <div className="customer-part" hidden={shown !== 'details'}>
        <div className="card-columns">
          <div>
            <CustomerDetails {...partProps} />
            {!offboarded && offboards && <Offboard customer={c} onChanged={changed} onSignedOut={onSignedOut} />}
          </div>
          <div>
            <Domains {...partProps} />
            <ExternalReferences {...partProps} />
          </div>
        </div>
      </div>
      <div className="customer-part" hidden={shown !== 'sites-and-requesters'}>
        <Sites {...partProps} />
        <Requesters {...partProps} />
      </div>
      <div className="customer-part" hidden={shown !== 'assets'}>
        <CustomerAssets customer={c} readOnly={catalogReadOnly} onSignedOut={onSignedOut} />
      </div>
      <div className="customer-part" hidden={shown !== 'services'}>
        <CustomerServices customer={c} readOnly={catalogReadOnly} onSignedOut={onSignedOut} />
      </div>
      <div className="customer-part" hidden={shown !== 'sla'}>
        <CustomerSla {...partProps} />
      </div>
    </div>
  )
}

export interface PartProps {
  customer: CustomerDetail
  readOnly: boolean
  onChanged: () => Promise<void>
  onSignedOut: () => void
}

/** What is typed while the details are edited. */
interface DetailsDraft {
  name: string
  legalName: string
  taxId: string
  taxCountry: string
  address: string
  phone: string
  website: string
  notes: string
}

const none = <span className="muted">—</span>

function CustomerDetails({ customer: c, readOnly, onChanged, onSignedOut }: PartProps) {
  const { t, locale } = useI18n()
  const action = useAction(onSignedOut)
  const [draft, setDraft] = useState<DetailsDraft | null>(null)
  const countryOptions = useMemo(() => countries(locale), [locale])

  function edit() {
    action.clear()
    setDraft({
      name: c.name,
      legalName: c.legal_name ?? '',
      taxId: c.tax_id ?? '',
      taxCountry: c.tax_country ?? '',
      address: c.address ?? '',
      phone: c.phone ?? '',
      website: c.website ?? '',
      notes: c.notes,
    })
  }

  function save(event: FormEvent) {
    event.preventDefault()
    if (!draft || !draft.name.trim()) return
    const details = {
      name: draft.name.trim(),
      legal_name: draft.legalName.trim() || null,
      tax_id: draft.taxId.trim() || null,
      tax_country: draft.taxCountry || null,
      address: draft.address.trim() || null,
      phone: draft.phone.trim() || null,
      website: draft.website.trim() || null,
      notes: draft.notes.trim(),
    }
    void action.run(() => updateCustomer(c.id, details)).then(async (ok) => {
      if (!ok) return
      setDraft(null)
      await onChanged()
    })
  }

  // A tax identifier always comes with its country: either one filled asks for the other.
  const taxStarted = Boolean(draft && (draft.taxId.trim() || draft.taxCountry))
  // A country no longer in the list still shows as it is stored.
  const shownCountries = draft?.taxCountry && !countryOptions.some((o) => o.code === draft.taxCountry)
    ? [{ code: draft.taxCountry, name: draft.taxCountry }, ...countryOptions]
    : countryOptions

  return (
    <Card title={t('customer.details')}>
      {draft === null ? (
        <>
          <dl className="label-values customer-facts">
            <div><dt>{t('customer.legalName')}</dt><dd>{c.legal_name ?? none}</dd></div>
            <div>
              <dt>{t('customer.taxId')}</dt>
              <dd>
                {c.tax_id && c.tax_country
                  ? t('customer.taxIdWithCountry', { id: c.tax_id, country: countryName(locale, c.tax_country) })
                  : none}
              </dd>
            </div>
            <div><dt>{t('customer.phone')}</dt><dd>{c.phone ?? none}</dd></div>
            <div>
              <dt>{t('customer.website')}</dt>
              <dd>{c.website ? <a href={c.website} target="_blank" rel="noopener noreferrer">{c.website}</a> : none}</dd>
            </div>
            <div><dt>{t('customer.address')}</dt><dd className="lines">{c.address ?? none}</dd></div>
            <div><dt>{t('customer.notes')}</dt><dd className="lines">{c.notes || none}</dd></div>
          </dl>
          {!readOnly && (
            <button type="button" className="link" onClick={edit}>{t('customer.edit')}</button>
          )}
        </>
      ) : (
        <form className="stacked" onSubmit={save}>
          <label>
            {t('customer.name')}
            <input required value={draft.name} onChange={(e) => setDraft({ ...draft, name: e.target.value })} />
          </label>
          <label>
            {t('customer.legalName')}
            <input value={draft.legalName} onChange={(e) => setDraft({ ...draft, legalName: e.target.value })} />
          </label>
          <div className="row">
            <label>
              {t('customer.taxId')}
              <input value={draft.taxId} required={taxStarted}
                onChange={(e) => setDraft({ ...draft, taxId: e.target.value })} />
            </label>
            <label>
              {t('customer.taxCountry')}
              <select value={draft.taxCountry} required={taxStarted}
                onChange={(e) => setDraft({ ...draft, taxCountry: e.target.value })}>
                <option value="">{t('customer.noCountry')}</option>
                {shownCountries.map((o) => <option key={o.code} value={o.code}>{o.name}</option>)}
              </select>
            </label>
          </div>
          <p className="hint">{t('customer.taxIdHint')}</p>
          <label>
            {t('customer.address')}
            <textarea rows={3} value={draft.address} onChange={(e) => setDraft({ ...draft, address: e.target.value })} />
          </label>
          <label>
            {t('customer.phone')}
            <input type="tel" value={draft.phone} onChange={(e) => setDraft({ ...draft, phone: e.target.value })} />
          </label>
          <label>
            {t('customer.website')}
            <input value={draft.website} placeholder={t('customer.websitePlaceholder')}
              onChange={(e) => setDraft({ ...draft, website: e.target.value })} />
          </label>
          <label>
            {t('customer.notes')}
            <textarea rows={4} value={draft.notes} onChange={(e) => setDraft({ ...draft, notes: e.target.value })} />
          </label>
          <p className="hint">{t('customer.notesHint')}</p>
          <div className="row">
            <button type="submit" disabled={action.busy || !draft.name.trim()}>{t('action.save')}</button>
            <button type="button" className="quiet" onClick={() => { setDraft(null); action.clear() }}>
              {t('action.cancel')}
            </button>
          </div>
        </form>
      )}
      <Problem error={action.error} />
    </Card>
  )
}

function Domains({ customer: c, readOnly, onChanged, onSignedOut }: PartProps) {
  const { t } = useI18n()
  const action = useAction(onSignedOut)
  const [domain, setDomain] = useState('')
  // Whose a domain's unknown senders are is for agents with access to all customers to say;
  // removing one is not.
  const { allCustomers } = useSession()

  function add(event: FormEvent) {
    event.preventDefault()
    if (!domain.trim()) return
    void action.run(() => addDomain(c.id, domain.trim())).then(async (ok) => {
      if (!ok) return
      setDomain('')
      await onChanged()
    })
  }

  function remove(d: string) {
    void action.run(() => removeDomain(c.id, d)).then(async (ok) => { if (ok) await onChanged() })
  }

  return (
    <Card title={t('customer.domains')}>
      <p className="hint">{t('customer.domainsHint')}</p>
      {c.domains.length === 0 ? (
        <p className="empty">
          {!readOnly && allCustomers
            ? t('customer.noDomainsAdd', { action: t('customer.addDomain') })
            : t('customer.noDomains')}
        </p>
      ) : (
        // Each domain a pill; its cross, named for screen readers and under the pointer, removes it.
        <ul className="chips cross-pills">
          {c.domains.map((d) => (
            <li key={d}>
              {d}
              {!readOnly && (
                <button type="button" disabled={action.busy} aria-label={t('customer.removeDomain', { domain: d })}
                  title={t('customer.removeDomain', { domain: d })} onClick={() => remove(d)}>
                  <span aria-hidden="true">×</span>
                </button>
              )}
            </li>
          ))}
        </ul>
      )}
      {!readOnly && !allCustomers && <p className="hint">{t('customer.domainsForAllCustomers')}</p>}
      {!readOnly && allCustomers && (
        <form className="inline-form" onSubmit={add}>
          <label>
            {t('customer.domain')}
            <input value={domain} placeholder={t('customer.domainPlaceholder')} onChange={(e) => setDomain(e.target.value)} />
          </label>
          <button type="submit" disabled={action.busy || !domain.trim()}>{t('customer.addDomain')}</button>
        </form>
      )}
      <Problem error={action.error} />
    </Card>
  )
}

/** What a name of a list is indented by for each level it is nested in: no-break spaces, which
 * an option keeps, where ordinary spaces would collapse. */
const INDENT = '\u00a0\u00a0\u00a0'

/** How deep each name of a list is nested, its parent being listed before it. */
function depths(list: NameList): Map<string, number> {
  const depth = new Map<string, number>()
  for (const n of list.names) depth.set(n.name, n.parent ? (depth.get(n.parent) ?? 0) + 1 : 0)
  return depth
}

/** The value of the choice "Other…" among the systems: no system's name starts with a space, since
 * the core trims them. */
const OTHER_SYSTEM = ' other'

function ExternalReferences({ customer: c, readOnly, onChanged, onSignedOut }: PartProps) {
  const { t, formatTime } = useI18n()
  const action = useAction(onSignedOut)
  const [system, setSystem] = useState('')
  const [name, setName] = useState('')
  // The systems in use across all customers, offered so that the same one is spelled alike.
  const systems = useLoad(listExternalSystems, onSignedOut)
  const { reload: reloadSystems } = systems
  // The names add-ons list of their systems: in such a system a name is picked, not typed.
  const lists = useLoad(listNameLists, onSignedOut)
  const { reload: reloadLists } = lists
  // Both follow the add-ons while the page is open: a new add-on's system is offered once the
  // add-on sends its list.
  usePoll((ownRefresh) => Promise.all([reloadSystems(ownRefresh), reloadLists(ownRefresh)]))
  const listOf = (typed: string) =>
    (lists.data ?? []).find((l) => l.system.toLowerCase() === typed.trim().toLowerCase())
  const list = listOf(system)
  // What the hint under the form names: the add-on, as the rest of the UI names it, its system and
  // when it last sent the list.
  const listed = list && { addon: addonName(list.addon, list.addon_display_name), system: list.system, time: formatTime(list.updated_at) }
  const nesting = useMemo(() => (list ? depths(list) : new Map<string, number>()), [list])
  // With a list of customers no listed name can be picked: the names read are their customers',
  // and one that no customer has yet is given by an agent with access to all customers.
  const { allCustomers } = useSession()
  const canPickName = !list || allCustomers
  // The systems whose add-ons list names, spelled as their add-on spells them; an add-on whose
  // list is empty lists none.
  const listedSystems = useMemo(
    () => (lists.data ?? []).filter((l) => l.names.length > 0).map((l) => l.system),
    [lists.data],
  )
  // Listed systems first, then the others in use.
  const offered = useMemo(() => {
    const seen = new Set<string>()
    return [...listedSystems, ...(systems.data ?? [])].filter((s) => {
      const key = s.toLowerCase()
      if (seen.has(key)) return false
      seen.add(key)
      return true
    })
  }, [listedSystems, systems.data])
  // The system offered as `typed`, ignoring case, as it is offered: a list loaded after the
  // systems in use can spell a system another way.
  const offeredAs = (typed: string) =>
    offered.find((s) => s.toLowerCase() === typed.trim().toLowerCase())
  // "Other…" was chosen, to type a system with no add-on, such as one only imports use.
  const [otherChosen, setOtherChosen] = useState(false)
  // With no system to offer there is nothing to pick: the system is typed.
  const noneOffered = lists.data !== null && systems.data !== null && offered.length === 0
  // A system chosen that is no longer offered, its last reference removed, stays typed, so that
  // the dropdown never shows a system other than the one added.
  const systemTyped = noneOffered || otherChosen || (system !== '' && !offeredAs(system))

  // A name typed for one system is no name picked from another's list, nor the other way round.
  function chooseSystem(typed: string) {
    if (listOf(typed) !== list) setName('')
    setSystem(typed)
  }

  function pickSystem(value: string) {
    setOtherChosen(value === OTHER_SYSTEM)
    chooseSystem(value === OTHER_SYSTEM ? '' : value)
  }

  function add(event: FormEvent) {
    event.preventDefault()
    if (!system.trim() || !name.trim()) return
    // A system offered is added as it is offered, also when typed after "Other…" in another case.
    // It is matched here rather than while typing, where picking it would take the field away
    // from an agent typing a longer name that begins the same.
    const spelled = offeredAs(system) ?? system.trim()
    void action.run(() => addExternalReference(c.id, spelled, name.trim())).then(async (ok) => {
      if (!ok) return
      // The system added is in use from now on: the dropdown shows it, as its own spelling.
      setOtherChosen(false)
      setSystem(spelled)
      setName('')
      await Promise.all([onChanged(), reloadSystems(), reloadLists()])
    })
  }

  function remove(referenceId: string) {
    void action.run(() => removeExternalReference(referenceId)).then(async (ok) => {
      if (ok) await Promise.all([onChanged(), reloadSystems(), reloadLists()])
    })
  }

  return (
    <Card title={t('externalReferences.title')}>
      <p className="hint">
        {/* The systems named are those installed, through the add-ons that list their names. */}
        {listedSystems.length > 0
          ? t('externalReferences.hintNamingSystems', { systems: listedSystems.join(', ') })
          : t('externalReferences.hint')}{' '}
        {t('externalReferences.hintUse')}
      </p>
      {c.external_references.length === 0 ? (
        <p className="empty">
          {readOnly
            ? t('externalReferences.empty')
            : t('externalReferences.emptyAdd', { action: t('externalReferences.add') })}
        </p>
      ) : (
        <table className="data">
          <thead>
            <tr>
              <th>{t('externalReferences.system')}</th><th>{t('externalReferences.name')}</th>
              <th><span className="visually-hidden">{t('table.actions')}</span></th>
            </tr>
          </thead>
          <tbody>
            {c.external_references.map((r) => (
              <tr key={r.id}>
                <td>{r.system}</td>
                <td>{r.name}</td>
                <td className="row-actions">
                  {!readOnly && (
                    <button type="button" className="link danger" disabled={action.busy}
                      aria-label={t('externalReferences.removeNamed', { name: r.name, system: r.system })}
                      onClick={() => remove(r.id)}>
                      {t('action.remove')}
                    </button>
                  )}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      {!readOnly && (
        <form className="inline-form" onSubmit={add}>
          {!noneOffered && <label>
            {t('externalReferences.system')}
            <select required value={systemTyped ? OTHER_SYSTEM : (offeredAs(system) ?? '')} onChange={(e) => pickSystem(e.target.value)}>
              <option value="">{t('externalReferences.chooseSystem')}</option>
              {offered.map((s) => <option key={s} value={s}>{s}</option>)}
              <option value={OTHER_SYSTEM}>{t('externalReferences.otherSystem')}</option>
            </select>
          </label>}
          {systemTyped && <label>
            {noneOffered ? t('externalReferences.system') : t('externalReferences.otherSystemName')}
            <input required value={system} onChange={(e) => chooseSystem(e.target.value)} />
          </label>}
          {canPickName && <label>
            {t('externalReferences.name')}
            {list ? (
              <select required value={name} onChange={(e) => setName(e.target.value)}>
                <option value="">{t('externalReferences.chooseName')}</option>
                {list.names.map((n) => {
                  const indent = INDENT.repeat(nesting.get(n.name) ?? 0)
                  return (
                    <option key={n.name} value={n.name} disabled={!!n.customer}>
                      {indent}
                      {!n.customer
                        ? n.name
                        : n.customer.id === c.id
                          ? t('externalReferences.nameOfThisCustomer', { name: n.name })
                          : t('externalReferences.nameOf', { name: n.name, customer: n.customer.name })}
                    </option>
                  )
                })}
              </select>
            ) : (
              <input required value={name} onChange={(e) => setName(e.target.value)} />
            )}
          </label>}
          <button type="submit" disabled={action.busy || !canPickName || !system.trim() || !name.trim()}>{t('externalReferences.add')}</button>
        </form>
      )}
      {!readOnly && list && listed && (
        <p className="hint">
          {!canPickName
            ? t('externalReferences.listedForAllCustomers', listed)
            : list.names.length === 0
              ? t('externalReferences.listedNone', listed)
              : t('externalReferences.listedBy', listed)}
        </p>
      )}
      <Problem error={action.error} />
    </Card>
  )
}

function Sites({ customer: c, readOnly, onChanged, onSignedOut }: PartProps) {
  const { t, formatTime, formatNumber } = useI18n()
  const action = useAction(onSignedOut)
  // The site being edited, with what is typed for it.
  const [editing, setEditing] = useState<{ id: string; name: string; address: string } | null>(null)
  const [name, setName] = useState('')
  const [address, setAddress] = useState('')
  const id = useId()

  function add(event: FormEvent) {
    event.preventDefault()
    if (!name.trim() || !address.trim()) return
    void action.run(() => addSite(c.id, name.trim(), address.trim())).then(async (ok) => {
      if (!ok) return
      setName('')
      setAddress('')
      await onChanged()
    })
  }

  function save(event: FormEvent) {
    event.preventDefault()
    if (!editing || !editing.name.trim() || !editing.address.trim()) return
    void action.run(() => updateSite(editing.id, editing.name.trim(), editing.address.trim())).then(async (ok) => {
      if (!ok) return
      setEditing(null)
      await onChanged()
    })
  }

  /** What retiring the site asks, naming the requesters at it and the assets that lose it. */
  function retireQuestion(name: string, requesters: string[], assets: string[]): string {
    const who = requesters.join(', ')
    const what = assets.join(', ')
    if (assets.length === 0) {
      return requesters.length === 0
        ? t('sites.confirmRetire', { name })
        : t('sites.confirmRetireWithRequesters', { name, count: requesters.length, requesters: who })
    }
    if (requesters.length === 0) return t('sites.confirmRetireWithAssets', { name, count: assets.length, assets: what })
    return requesters.length === 1
      ? t('sites.confirmRetireWithRequesterAndAssets', { name, count: assets.length, requesters: who, assets: what })
      : t('sites.confirmRetireWithRequestersAndAssets', {
        name, count: assets.length, requesterCount: formatNumber(requesters.length), requesters: who, assets: what,
      })
  }

  function retire(siteId: string, siteName: string) {
    // The requesters and assets named are those at the site now, not when the page was loaded.
    let question = ''
    void action.run(async () => {
      const [fresh, assets] = await Promise.all([getCustomer(c.id), listCustomerAssets(c.id)])
      const requesters = fresh.requester_list.filter((r) => r.site_id === siteId).map((r) => requesterLabel(t, r.name, r.addresses[0]))
      // The active assets that lose the site: those at it now, also through a holder who is there
      // and leaves it, and those whose own site it is, even while they are with their holder
      // elsewhere.
      const leaving = assets
        .filter((a) => !a.retired_at && (a.at_site?.id === siteId || a.site?.id === siteId))
        .map((a) => a.name)
      question = retireQuestion(siteName, requesters, leaving)
    }).then((ok) => {
      if (!ok || !window.confirm(question)) return
      void action.run(() => retireSite(siteId)).then(async (done) => { if (done) await onChanged() })
    })
  }

  return (
    <Card title={t('sites.title')}>
      <p className="hint">{t('sites.hint')}</p>
      {c.sites.length === 0 ? (
        <p className="empty">{readOnly ? t('sites.empty') : t('sites.emptyAdd', { action: t('sites.add') })}</p>
      ) : (
        // The row being edited submits the form below by its id, so that the table sits in no form.
        <table className="data">
          <thead>
            <tr>
              <th>{t('sites.name')}</th><th>{t('sites.address')}</th>
              <th><span className="visually-hidden">{t('table.actions')}</span></th>
            </tr>
          </thead>
          <tbody>
            {c.sites.map((s) => editing?.id === s.id ? (
              // Its own key: reusing the shown row would turn the clicked Edit button into Save.
              <tr key={`${s.id}-edit`}>
                <td>
                  <input form={`${id}-edit`} aria-label={t('sites.name')} required value={editing.name}
                    onChange={(e) => setEditing({ ...editing, name: e.target.value })} />
                </td>
                <td>
                  <input form={`${id}-edit`} aria-label={t('sites.address')} required value={editing.address}
                    onChange={(e) => setEditing({ ...editing, address: e.target.value })} />
                </td>
                <td className="row-actions">
                  <button type="submit" form={`${id}-edit`} disabled={action.busy}>{t('action.save')}</button>
                  <button type="button" className="quiet" onClick={() => { setEditing(null); action.clear() }}>
                    {t('action.cancel')}
                  </button>
                </td>
              </tr>
            ) : (
              <tr key={s.id} className={s.retired_at ? 'retired' : ''}>
                <td>
                  {s.name}
                  {s.retired_at && (
                    <> <Tag tone="ended">{t('sites.retired', { date: formatTime(s.retired_at) })}</Tag></>
                  )}
                </td>
                <td>{s.address}</td>
                <td className="row-actions">
                  {!readOnly && (
                    <>
                      {/* A retired site can still be corrected; retiring is for good. */}
                      <button type="button" className="link" disabled={action.busy}
                        aria-label={t('sites.editNamed', { name: s.name })}
                        onClick={() => { setEditing({ id: s.id, name: s.name, address: s.address }); action.clear() }}>
                        {t('action.edit')}
                      </button>
                      {!s.retired_at && (
                        <button type="button" className="link danger" disabled={action.busy}
                          aria-label={t('sites.retireNamed', { name: s.name })}
                          onClick={() => retire(s.id, s.name)}>
                          {t('sites.retire')}
                        </button>
                      )}
                    </>
                  )}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      {editing && <form id={`${id}-edit`} onSubmit={save} />}
      {!readOnly && (
        <form className="inline-form" onSubmit={add}>
          <label>
            {t('sites.name')}
            <input required value={name} onChange={(e) => setName(e.target.value)} />
          </label>
          <label>
            {t('sites.address')}
            <input required value={address} placeholder={t('sites.addressPlaceholder')}
              onChange={(e) => setAddress(e.target.value)} />
          </label>
          <button type="submit" disabled={action.busy || !name.trim() || !address.trim()}>{t('sites.add')}</button>
        </form>
      )}
      <Problem error={action.error} />
    </Card>
  )
}

function Requesters({ customer: c, readOnly, onChanged, onSignedOut }: PartProps) {
  const { t, formatNumber } = useI18n()
  const { allCustomers } = useSession()
  const action = useAction(onSignedOut)
  const [email, setEmail] = useState('')
  const [name, setName] = useState('')
  const siteName = (siteId: string | null | undefined) => c.sites.find((s) => s.id === siteId)?.name

  function add(event: FormEvent) {
    event.preventDefault()
    if (!email.trim()) return
    void action.run(() => addRequester(c.id, email.trim(), name.trim() || null)).then(async (ok) => {
      if (!ok) return
      setEmail('')
      setName('')
      await onChanged()
    })
  }

  /** Marks the requester a key requester written to at `contact`, or unmarks them when empty. */
  function setKey(requesterId: string, contact: string) {
    void action
      .run(() => (contact ? markKeyRequester(requesterId, contact) : unmarkKeyRequester(requesterId)))
      .then(async (ok) => {
        if (ok) await onChanged()
      })
  }

  return (
    <Card title={t('customer.requesters')}>
      {c.requester_list.length === 0 ? (
        <p className="empty">
          {readOnly ? t('customer.noRequesters')
            : allCustomers || c.domains.length > 0
              ? t('customer.noRequestersAdd', { action: t('customer.addRequester') })
              // New addresses outside the customer's domains are not for a limited agent to give to it.
              : t('customer.noRequestersNoDomain')}
        </p>
      ) : (
        // Each requester's page has their addresses and details, and changes them.
        <>
          <p className="hint">{t('customer.keyRequestersHint')}</p>
          <table className="data">
            <thead>
              <tr>
                <th>{t('customer.requesterName')}</th><th>{t('customer.requesterAddresses')}</th>
                <th>{t('customer.requesterSite')}</th>
                <th>{t('customer.keyRequester')}</th>
                <th className="figure">{t('customer.requesterTickets')}</th>
              </tr>
            </thead>
            <tbody>
              {c.requester_list.map((r) => {
                const label = requesterLabel(t, r.name, r.addresses[0])
                return (
                  <tr key={r.id}>
                    {/* Names and addresses wrap, addresses after their @, so that the table keeps
                        to its panel. */}
                    <td className="wrap">
                      <a href={requesterHref(r.id)}>{breakAfterAt(label)}</a>
                      {r.departed && <DepartedMarker />}
                    </td>
                    <td className="wrap">
                      <ul className="plain">{r.addresses.map((a) => <li key={a}>{breakAfterAt(a)}</li>)}</ul>
                    </td>
                    <td>{siteName(r.site_id) ?? <span className="muted">—</span>}</td>
                    <td>
                      {readOnly || r.departed ? (
                        // A departed requester is not a key requester, and cannot be marked one.
                        r.contact_address
                          ? t('customer.keyRequesterAt', { address: r.contact_address })
                          : <span className="muted">—</span>
                      ) : (
                        <select aria-label={t('customer.keyRequesterOf', { requester: label })}
                          value={r.contact_address ?? ''} disabled={action.busy}
                          onChange={(e) => setKey(r.id, e.target.value)}>
                          <option value="">{t('customer.notKeyRequester')}</option>
                          {r.addresses.map((a) => (
                            // The column says "Key requester": the address alone keeps the list narrow.
                            <option key={a} value={a}>{a}</option>
                          ))}
                        </select>
                      )}
                    </td>
                    <td className="figure">{formatNumber(r.tickets)}</td>
                  </tr>
                )
              })}
            </tbody>
          </table>
        </>
      )}
      {!readOnly && (
        <form className="inline-form" onSubmit={add}>
          <label>
            {t('customer.requesterEmail')}
            <input type="email" required value={email} onChange={(e) => setEmail(e.target.value)} />
          </label>
          <label>
            {t('customer.requesterNameOptional')}
            <input value={name} onChange={(e) => setName(e.target.value)} />
          </label>
          <button type="submit" disabled={action.busy || !email.trim()}>{t('customer.addRequester')}</button>
        </form>
      )}
      <Problem error={action.error} />
    </Card>
  )
}

function CustomerServices({ customer: c, readOnly, onSignedOut }: Omit<PartProps, 'onChanged'>) {
  const { t } = useI18n()
  const load = useCallback(() => listCustomerServices(c.id), [c.id])
  const used = useLoad(load, onSignedOut)
  const all = useLoad(loadServices, onSignedOut)
  const action = useAction(onSignedOut)
  const [serviceId, setServiceId] = useState('')
  const candidates = all.data?.filter((s) => !s.retired_at && !used.data?.some((u) => u.id === s.id)) ?? []

  function start(event: FormEvent) {
    event.preventDefault()
    if (!serviceId) return
    void action.run(() => startUsingService(serviceId, c.id)).then(async (ok) => {
      if (!ok) return
      setServiceId('')
      await used.reload()
    })
  }

  function stop(service: string) {
    void action.run(() => stopUsingService(service, c.id)).then(async (ok) => { if (ok) await used.reload() })
  }

  return (
    <Card title={t('customerServices.title')}>
      {c.is_help_desk && <p className="hint">{t('customerServices.helpDeskUsesAll')}</p>}
      <Problem error={used.error ?? all.error} />
      {used.data?.length === 0 && (
        <p className="empty">
          {readOnly || candidates.length === 0 ? t('customerServices.empty')
            : t('customerServices.emptyStart', { action: t('customerServices.start') })}
        </p>
      )}
      {used.data && used.data.length > 0 && (
        <ul className="items">
          {used.data.map((s) => (
            <li key={s.id}>
              <a href={serviceHref(s.id)}>{s.name}</a>
              {s.retired_at && <> <Tag tone="ended">{t('marker.retired')}</Tag></>}
              {!readOnly && !c.is_help_desk && (
                <button type="button" className="link danger" disabled={action.busy}
                  aria-label={t('customerServices.stopNamed', { name: s.name })} onClick={() => stop(s.id)}>
                  {t('customerServices.stop')}
                </button>
              )}
            </li>
          ))}
        </ul>
      )}
      {!readOnly && !c.is_help_desk && (
        <form className="inline-form" onSubmit={start}>
          <label>
            {t('customerServices.service')}
            <select value={serviceId} disabled={!all.data || candidates.length === 0}
              onChange={(e) => setServiceId(e.target.value)}>
              <option value="">
                {all.data && candidates.length === 0 ? t('customerServices.noneLeft') : t('service.choose')}
              </option>
              {candidates.map((s) => <option key={s.id} value={s.id}>{s.name}</option>)}
            </select>
          </label>
          <button type="submit" disabled={action.busy || !serviceId}>{t('customerServices.start')}</button>
        </form>
      )}
      <Problem error={action.error} />
    </Card>
  )
}

function Offboard({ customer: c, onChanged, onSignedOut }: Omit<PartProps, 'readOnly'>) {
  const { t } = useI18n()
  const action = useAction(onSignedOut)

  function offboard() {
    if (!window.confirm(t('customer.confirmOffboard', { name: c.name }))) return
    void action.run(() => offboardCustomer(c.id)).then(async (ok) => { if (ok) await onChanged() })
  }

  return (
    <Card className="danger-zone">
      <div className="danger-row">
        <p className="hint">{t('customer.offboardHint')}</p>
        <button type="button" className="danger" disabled={action.busy} onClick={offboard}>
          {t('customer.offboard')}
        </button>
      </div>
      <Problem error={action.error} />
    </Card>
  )
}

function BringBack({ customer: c, onChanged, onSignedOut }: Omit<PartProps, 'readOnly'>) {
  const { t } = useI18n()
  const action = useAction(onSignedOut)

  function bringBack() {
    if (!window.confirm(t('customer.confirmBringBack', { name: c.name }))) return
    void action.run(() => bringBackCustomer(c.id)).then(async (ok) => { if (ok) await onChanged() })
  }

  return (
    <Card>
      <div className="danger-row">
        <p className="hint">{t('customer.bringBackHint')}</p>
        <button type="button" disabled={action.busy} onClick={bringBack}>{t('customer.bringBack')}</button>
      </div>
      <Problem error={action.error} />
    </Card>
  )
}
