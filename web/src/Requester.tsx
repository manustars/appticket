import { useCallback, useId, useState, type FormEvent } from 'react'
import {
  addRequesterAddress,
  bringBackRequester,
  departRequester,
  getCustomer,
  getRequester,
  listCustomers,
  listTickets,
  mergeRequester,
  moveRequester,
  removeRequesterAddress,
  updateRequester,
  type CustomerDetail,
  type Moved,
  type RequesterDetail,
} from './api/client'
import { HeldAssets } from './Assets'
import { Card } from './Card'
import { useI18n } from './i18n/context'
import { breakAfterAt, requesterLabel } from './people'
import { PageHead } from './PageHead'
import { Problem } from './Problem'
import { customerHref, customersHref } from './route'
import { useSession } from './session'
import { Tag } from './Tag'
import { TicketTable } from './Tickets'
import { RequesterMoveWarnings } from './MoveWarnings'
import { useMovePreview } from './movePreview'
import { useAction, useLoad } from './useAction'
import { useKeyboardPlace } from './useKeyboardPlace'

interface PageProps {
  id: string
  /** Called after a change, so the lists follow it. */
  onChanged: () => void
  onSignedOut: () => void
}

/**
 * A requester's page: who they are, their addresses and when they last signed in to the portal,
 * and the assets they hold; their leaving and what puts a wrong record right (merging, moving);
 * then their tickets.
 */
export function RequesterPage({ id, onChanged, onSignedOut }: PageProps) {
  const { t, formatTime } = useI18n()
  const { can } = useSession()
  const load = useCallback(() => getRequester(id), [id])
  const requester = useLoad(load, onSignedOut)
  const loadTickets = useCallback(() => listTickets({ requester: id }), [id])
  const tickets = useLoad(loadTickets, onSignedOut)
  const { reload } = requester
  const changed = useCallback(async () => {
    await reload()
    onChanged()
  }, [reload, onChanged])
  // Merging and moving change the requester's tickets too.
  const reloadTickets = tickets.reload
  const changedWithTickets = useCallback(async () => {
    await changed()
    await reloadTickets()
  }, [changed, reloadTickets])

  const r = requester.data
  if (!r) {
    return (
      <div className="page">
        <PageHead back={{ href: customersHref, label: t('customer.back') }} />
        <Problem error={requester.error} />
      </div>
    )
  }
  // An offboarded customer's requesters stay as they were.
  const readOnly = r.customer.offboarded || !can('customers.manage')
  return (
    <div className="page requester-page">
      <PageHead back={{ href: customerHref(r.customer.id, 'sites-and-requesters'), label: t('requester.back', { customer: r.customer.name }) }}
        title={requesterLabel(t, r.name, r.addresses[0])} line={(r.departed_at || r.customer.offboarded) ? <>
          {r.departed_at && <Tag tone="ended">{t('requester.departedOn', { date: formatTime(r.departed_at) })}</Tag>}
          {r.customer.offboarded && <Tag tone="ended">{t('marker.offboarded')}</Tag>}
        </> : null} />
      {r.departed_at && <p className="notice">{t('requester.departedNotice')}</p>}
      <Problem error={requester.error} />
      <div className="card-columns">
        <Details requester={r} readOnly={readOnly} onChanged={changed} onSignedOut={onSignedOut} />
        <div>
          <Addresses requester={r} readOnly={readOnly} onChanged={changed} onSignedOut={onSignedOut} />
          <Card title={t('requester.portal')}>
            {r.portal_signed_in_at
              ? <p>{t('requester.portalSignedIn', { date: formatTime(r.portal_signed_in_at) })}</p>
              : <p className="muted">{t('requester.portalNever')}</p>}
          </Card>
        </div>
      </div>
      <Card title={t('requester.heldAssets')}>
        <HeldAssets assets={r.held_assets}
          settable={can('catalog.manage') && !r.departed_at && !r.customer.offboarded} />
      </Card>
      {/* Side by side as they come, since which of them there are depends on the agent and the requester. */}
      <div className="card-columns">
        {!readOnly && <Departure requester={r} onChanged={changed} onSignedOut={onSignedOut} />}
        {/* A departed requester does not remain from a merge: they come back first, or are merged into another. */}
        {!readOnly && !r.departed_at && <Merge requester={r} onChanged={changedWithTickets} onSignedOut={onSignedOut} />}
        {!r.customer.offboarded && can('tickets.move') && (
          <MoveRequester requester={r} onChanged={changedWithTickets} onSignedOut={onSignedOut} />
        )}
      </div>
      {/* Last: there can be many, and they come after the rest, which they would push down. */}
      <Card title={t('requester.tickets')}>
        <Problem error={tickets.error} />
        {tickets.data?.length === 0 && <p className="empty">
          {r.departed_at || r.customer.offboarded ? t('requester.noTickets')
            : t('requester.noTicketsYet', { tickets: t('desk.tickets') })}
        </p>}
        {/* Every ticket here is theirs: no line under each title repeats who. */}
        {tickets.data && tickets.data.length > 0 && <TicketTable tickets={tickets.data} />}
      </Card>
    </div>
  )
}

interface PartProps {
  requester: RequesterDetail
  readOnly: boolean
  onChanged: () => Promise<void>
  onSignedOut: () => void
}

/** What is typed while the details are edited. */
interface Draft {
  name: string
  phones: string[]
  jobTitle: string
  notes: string
  siteId: string
}

function Details({ requester: r, readOnly, onChanged, onSignedOut }: PartProps) {
  const { t } = useI18n()
  const action = useAction(onSignedOut)
  const [draft, setDraft] = useState<Draft | null>(null)
  // The customer's sites, to choose from while editing.
  const [customer, setCustomer] = useState<CustomerDetail | null>(null)

  function edit() {
    action.clear()
    setDraft({
      name: r.name ?? '',
      phones: r.phone_numbers.length ? [...r.phone_numbers] : [''],
      jobTitle: r.job_title ?? '',
      notes: r.notes,
      siteId: r.site?.id ?? '',
    })
    void action.run(() => getCustomer(r.customer.id).then(setCustomer))
  }

  function save(event: FormEvent) {
    event.preventDefault()
    if (!draft) return
    const details = {
      name: draft.name.trim() || null,
      // Empty rows are the ones the agent did not fill: they are not numbers.
      phone_numbers: draft.phones.map((p) => p.trim()).filter(Boolean),
      job_title: draft.jobTitle.trim() || null,
      notes: draft.notes.trim(),
      site_id: draft.siteId || null,
    }
    void action.run(() => updateRequester(r.id, details)).then(async (ok) => {
      if (!ok) return
      setDraft(null)
      await onChanged()
    })
  }

  const setPhone = (index: number, value: string) =>
    draft && setDraft({ ...draft, phones: draft.phones.map((p, i) => (i === index ? value : p)) })
  const activeSites = customer?.sites.filter((s) => !s.retired_at) ?? []

  return (
    <Card title={t('requester.details')}>
      {draft === null ? (
        <>
          <dl className="label-values requester-facts">
            <div><dt>{t('requester.name')}</dt><dd>{r.name ?? <span className="muted">—</span>}</dd></div>
            <div>
              <dt>{t('requester.phones')}</dt>
              <dd>
                {r.phone_numbers.length === 0 ? <span className="muted">—</span> : (
                  <ul className="plain">{r.phone_numbers.map((p, i) => <li key={i}>{p}</li>)}</ul>
                )}
              </dd>
            </div>
            <div><dt>{t('requester.jobTitle')}</dt><dd>{r.job_title ?? <span className="muted">—</span>}</dd></div>
            <div><dt>{t('requester.site')}</dt><dd>{r.site?.name ?? <span className="muted">—</span>}</dd></div>
            <div>
              <dt>{t('requester.notes')}</dt>
              <dd className="notes">{r.notes || <span className="muted">—</span>}</dd>
            </div>
          </dl>
          {!readOnly && (
            <button type="button" className="link" onClick={edit}>{t('requester.edit')}</button>
          )}
        </>
      ) : (
        <form className="stacked" onSubmit={save}>
          <label>
            {t('requester.name')}
            <input value={draft.name} onChange={(e) => setDraft({ ...draft, name: e.target.value })} />
          </label>
          <fieldset>
            <legend>{t('requester.phones')}</legend>
            {draft.phones.map((phone, index) => (
              <div className="row" key={index}>
                <input type="tel" value={phone} aria-label={t('requester.phoneNumber', { position: index + 1 })}
                  onChange={(e) => setPhone(index, e.target.value)} />
                <button type="button" className="link danger"
                  aria-label={t('requester.removePhoneNumber', { position: index + 1 })}
                  onClick={() => setDraft({ ...draft, phones: draft.phones.filter((_, i) => i !== index) })}>
                  {t('action.remove')}
                </button>
              </div>
            ))}
            <button type="button" className="link" onClick={() => setDraft({ ...draft, phones: [...draft.phones, ''] })}>
              {t('requester.addPhoneNumber')}
            </button>
          </fieldset>
          <label>
            {t('requester.jobTitle')}
            <input value={draft.jobTitle} onChange={(e) => setDraft({ ...draft, jobTitle: e.target.value })} />
          </label>
          <label>
            {t('requester.site')}
            <select value={draft.siteId} onChange={(e) => setDraft({ ...draft, siteId: e.target.value })}>
              <option value="">{t('requester.noSite')}</option>
              {activeSites.map((s) => <option key={s.id} value={s.id}>{s.name}</option>)}
            </select>
          </label>
          <label>
            {t('requester.notes')}
            <textarea rows={4} value={draft.notes} onChange={(e) => setDraft({ ...draft, notes: e.target.value })} />
          </label>
          <p className="hint">{t('requester.notesHint')}</p>
          <div className="row">
            <button type="submit" disabled={action.busy}>{t('action.save')}</button>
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

function Addresses({ requester: r, readOnly, onChanged, onSignedOut }: PartProps) {
  const { t } = useI18n()
  const action = useAction(onSignedOut)
  const [address, setAddress] = useState('')
  const placeKeyboard = useKeyboardPlace()
  const id = useId()
  const crossId = (a: string) => `${id}-remove-${a}`

  function add(event: FormEvent) {
    event.preventDefault()
    if (!address.trim()) return
    void action.run(() => addRequesterAddress(r.id, address.trim())).then(async (ok) => {
      if (!ok) return
      setAddress('')
      await onChanged()
    })
  }

  function remove(a: string, cross: Element) {
    if (!window.confirm(t('requester.confirmRemoveAddress', { address: a }))) return
    void action.run(() => removeRequesterAddress(r.id, a)).then(async (ok) => {
      if (!ok) return
      await onChanged()
      // The cross goes with its pill: the keyboard goes on to the next one, to the one before when
      // it was the last, or to the new address when no other can be removed.
      const place = r.addresses.indexOf(a)
      const others = [r.addresses[place + 1], r.addresses[place - 1]].filter((other) => other !== undefined)
      placeKeyboard(cross, ...others.map(crossId), `${id}-new`)
    })
  }

  return (
    <Card title={t('requester.addresses')}>
      <p className="hint">{t('requester.addressesHint')}</p>
      {r.addresses.length === 0 ? (
        <p className="empty">{t('requester.noAddresses')}</p>
      ) : (
        // Each address a pill; its cross, named for screen readers and under the pointer, removes it.
        <ul className="chips cross-pills">
          {r.addresses.map((a) => (
            <li key={a}>
              <span>{breakAfterAt(a)}</span>
              {/* A requester keeps at least one address. */}
              {!readOnly && r.addresses.length > 1 && (
                <button type="button" id={crossId(a)} disabled={action.busy}
                  aria-label={t('requester.removeAddress', { address: a })} title={t('requester.removeAddress', { address: a })}
                  onClick={(e) => remove(a, e.currentTarget)}>
                  <span aria-hidden="true">×</span>
                </button>
              )}
            </li>
          ))}
        </ul>
      )}
      {!readOnly && (
        <form className="inline-form" onSubmit={add}>
          <label>
            {t('requester.newAddress')}
            <input id={`${id}-new`} type="email" required value={address} onChange={(e) => setAddress(e.target.value)} />
          </label>
          <button type="submit" disabled={action.busy || !address.trim()}>{t('requester.addAddress')}</button>
        </form>
      )}
      <Problem error={action.error} />
    </Card>
  )
}

/** Merging another requester of the same customer, who is the same person, into this one. */
function Merge({ requester: r, onChanged, onSignedOut }: Omit<PartProps, 'readOnly'>) {
  const { t } = useI18n()
  const action = useAction(onSignedOut)
  const customerId = r.customer.id
  const loadCustomer = useCallback(() => getCustomer(customerId), [customerId])
  const customer = useLoad(loadCustomer, onSignedOut)
  const [other, setOther] = useState('')
  // Who was last merged into this requester, to say so.
  const [merged, setMerged] = useState<string | null>(null)
  const name = requesterLabel(t, r.name, r.addresses[0])
  // Any other requester of the same customer can be merged into this one, a departed one too.
  const candidates = customer.data?.requester_list.filter((q) => q.id !== r.id) ?? []
  const label = (q: (typeof candidates)[number]) => {
    const who = q.name && q.addresses[0] ? `${q.name} <${q.addresses[0]}>` : requesterLabel(t, q.name, q.addresses[0])
    return q.departed ? `${who} (${t('marker.departed')})` : who
  }

  function merge(event: FormEvent) {
    event.preventDefault()
    const chosen = candidates.find((q) => q.id === other)
    if (!chosen) return
    const otherName = requesterLabel(t, chosen.name, chosen.addresses[0])
    if (!window.confirm(t('requester.confirmMerge', { other: otherName, name }))) return
    void action.run(() => mergeRequester(r.id, chosen.id)).then(async (ok) => {
      if (!ok) return
      setOther('')
      setMerged(otherName)
      await customer.reload()
      await onChanged()
    })
  }

  return (
    <Card title={t('requester.merge')}>
      <p className="hint">{t('requester.mergeHint', { customer: r.customer.name })}</p>
      {customer.data && candidates.length === 0 && (
        <p className="empty">{t('requester.noneToMerge', { customer: r.customer.name })}</p>
      )}
      {candidates.length > 0 && (
        <form className="inline-form" onSubmit={merge}>
          <label>
            {t('requester.mergeWith')}
            <select value={other} onChange={(e) => { setOther(e.target.value); setMerged(null) }}>
              <option value="">{t('requester.choose')}</option>
              {candidates.map((q) => <option key={q.id} value={q.id}>{label(q)}</option>)}
            </select>
          </label>
          <button type="submit" disabled={action.busy || !other}>{t('requester.mergeSubmit')}</button>
        </form>
      )}
      {merged !== null && <p className="done" role="status">{t('requester.merged', { other: merged })}</p>}
      <Problem error={customer.error ?? action.error} />
    </Card>
  )
}

/** Moving a requester identified with the wrong customer, with all their tickets. */
function MoveRequester({ requester: r, onChanged, onSignedOut }: Omit<PartProps, 'readOnly'>) {
  const { t } = useI18n()
  const action = useAction(onSignedOut)
  const id = useId()
  const customers = useLoad(listCustomers, onSignedOut)
  const [customerId, setCustomerId] = useState('')
  const preview = useMovePreview(r.id, customerId, onSignedOut)
  // What the last move did, to say so.
  const [moved, setMoved] = useState<Moved | null>(null)
  const target = customers.data?.find((c) => c.id === customerId)
  const plan = preview.data
  // No card without another customer to move to, as for an agent whose customer access holds this
  // customer alone; it stays after a move, to say what the move did.
  if (customers.data && moved === null && !customers.data.some((c) => c.id !== r.customer.id)) return null

  function move(event: FormEvent) {
    event.preventDefault()
    if (!customerId) return
    let result: Moved | null = null
    void action.run(async () => { result = await moveRequester(r.id, customerId) }).then(async (ok) => {
      if (!ok) return
      setCustomerId('')
      setMoved(result)
      await onChanged()
    })
  }

  return (
    <Card title={t('requester.move')}>
      <p className="hint">{t('requester.moveHint')}</p>
      <form className="move" onSubmit={move}>
        <label htmlFor={`${id}-customer`}>{t('requester.moveTo')}</label>
        <select id={`${id}-customer`} value={customerId}
          onChange={(e) => { setCustomerId(e.target.value); setMoved(null) }}>
          <option value="">{t('customer.choose')}</option>
          {customers.data?.filter((c) => c.id !== r.customer.id).map((c) => (
            <option key={c.id} value={c.id}>{c.is_help_desk ? t('customer.helpDesk', { name: c.name }) : c.name}</option>
          ))}
        </select>
        {target && plan && (
          <RequesterMoveWarnings preview={plan} from={r.customer.name} to={target.name}
            heading={t('requester.moveWillUnlink')}
            lead={plan.tickets === 0
              ? t('requester.moveNoTickets')
              : t('requester.moveTakesTickets', { count: plan.tickets })} />
        )}
        <div className="move-foot">
          <button type="submit" disabled={action.busy || !target || !plan}>{t('requester.moveSubmit')}</button>
        </div>
      </form>
      {moved !== null && (
        <p className="done" role="status">
          {moved.moved === 0 ? t('requester.moved') : t('requester.movedWithTickets', { count: moved.moved })}
          {moved.unlinked > 0 && <> {t('ticket.unlinked', { count: moved.unlinked })}</>}
        </p>
      )}
      <Problem error={customers.error ?? preview.error ?? action.error} />
    </Card>
  )
}

/** Marking the requester departed, and bringing them back. */
function Departure({ requester: r, onChanged, onSignedOut }: Omit<PartProps, 'readOnly'>) {
  const { t } = useI18n()
  const action = useAction(onSignedOut)
  const name = requesterLabel(t, r.name, r.addresses[0])

  function depart() {
    // The assets named are those they hold now, not when the page was loaded.
    let question = ''
    void action.run(async () => {
      const held = (await getRequester(r.id)).held_assets.map((a) => a.name)
      question = held.length === 0
        ? t('requester.confirmDepart', { name })
        : t('requester.confirmDepartWithAssets', { name, count: held.length, assets: held.join(', ') })
    }).then((ok) => {
      if (!ok || !window.confirm(question)) return
      void action.run(() => departRequester(r.id)).then(async (done) => { if (done) await onChanged() })
    })
  }

  function bringBack() {
    void action.run(() => bringBackRequester(r.id)).then(async (ok) => { if (ok) await onChanged() })
  }

  return (
    <Card title={t('requester.departure')}>
      {r.departed_at ? (
        <div className="danger-row">
          <p className="hint">
            {r.addresses.length === 0 ? t('requester.comeBackNeedsAddress') : t('requester.comeBackHint')}
          </p>
          <button type="button" disabled={action.busy || r.addresses.length === 0} onClick={bringBack}>
            {t('requester.comeBack')}
          </button>
        </div>
      ) : (
        <div className="danger-row">
          <p className="hint">{t('requester.departHint')}</p>
          <button type="button" className="danger" disabled={action.busy} onClick={depart}>
            {t('requester.depart')}
          </button>
        </div>
      )}
      <Problem error={action.error} />
    </Card>
  )
}
