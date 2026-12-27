// The panel of a new ticket over the bench: an agent opens a ticket by hand, e.g. after a phone
// call, without leaving the queue and the open ticket under it. It is at an address of its own
// (newTicketHref in route.ts), which can give it an asset or a customer to start from; the rules of
// what is in it are in newTicketRules.ts.
import {
  useCallback, useEffect, useId, useRef, useState, type FormEvent, type ReactNode, type RefObject,
} from 'react'
import { flushSync } from 'react-dom'
import { getAsset, isNotFound, listCustomerAssets, listCustomers, openTicket, type Asset, type CustomerEntry } from './api/client'
import { Dialog } from './Dialog'
import { useI18n } from './i18n/context'
import {
  forCustomer, somethingTyped, startOf, type AssetChoice, type NewTicketFields,
} from './newTicketRules'
import { Problem } from './Problem'
import { holdAddress } from './route'
import { useSession } from './session'
import { priorities } from './slaWords'
import { TopicPicker } from './TopicPicker'
import { useAction, useLoad } from './useAction'
import { WaitingButton } from './WaitingButton'

const loadCustomers = () => listCustomers()

/** The most assets the core links as a ticket is opened. */
const mostAssets = 100

/** The ticket the panel opened. */
export interface JustOpened {
  number: number
  title: string
  customer: string
  topic: string | null
  assets: string[]
}

interface Props {
  /** What the address gives to start from, as it has it; '' for none. */
  asset: string
  customer: string
  /** What takes the keyboard as it closes, if what had it is gone. */
  fallback: RefObject<HTMLElement | null>
  /** Asked to close, with nothing in it that would be lost. */
  onClose: () => void
  /** The ticket is opened and the panel is gone. */
  onOpened: (ticket: JustOpened) => void
  onSignedOut: () => void
}

/**
 * Closing it asks first once the agent typed something, and so does leaving its address. While the
 * ticket is on its way it does not close: whether it was opened would not be known.
 */
export function NewTicketPanel({ asset, customer, fallback, onClose, onOpened, onSignedOut }: Props) {
  const { t } = useI18n()
  const canOpen = useSession().can('tickets.open')
  const [typed, setTyped] = useState(false)
  const [sending, setSending] = useState(false)
  // The panel goes before its address does, so that the keyboard can go to the ticket.
  const [done, setDone] = useState(false)
  // Asked once: it goes only a moment after it closed.
  const leaving = useRef(false)

  const mayLeave = useCallback(
    () => leaving.current || (!sending && (!typed || window.confirm(t('newTicket.confirmClose')))),
    [sending, typed, t])
  useEffect(() => (typed || sending ? holdAddress(mayLeave) : undefined), [typed, sending, mayLeave])

  const close = useCallback(() => {
    if (leaving.current) return true
    if (!mayLeave()) return false
    leaving.current = true
    onClose()
    return true
  }, [mayLeave, onClose])

  function opened(ticket: JustOpened) {
    leaving.current = true
    flushSync(() => setDone(true))
    onOpened(ticket)
  }

  if (done) return null
  return (
    <Dialog label={t('tickets.new')} className="ticket-panel" onClose={close} fallback={fallback}>
      <header>
        <h2>{t('tickets.new')}</h2>
        <button type="button" className="quiet" aria-label={t('action.close')} title={t('action.close')} onClick={close}>
          <span aria-hidden="true">×</span>
        </button>
      </header>
      {canOpen
        ? <Start asset={asset} customer={customer} onTyped={setTyped} onSending={setSending} onCancel={close}
            onOpened={opened} onSignedOut={onSignedOut} />
        : <p className="notice">{t('newTicket.notAllowed')}</p>}
    </Dialog>
  )
}

interface FormProps {
  /** Whether something in it would be lost by closing, whenever that changes (keep it stable). */
  onTyped: (typed: boolean) => void
  /** Whether the ticket is on its way (keep it stable). */
  onSending: (sending: boolean) => void
  onCancel: () => void
  onOpened: (ticket: JustOpened) => void
  onSignedOut: () => void
}

/**
 * The form, once what the address gives has been read; at once when it gives nothing. What could not
 * be filled in is said above it: an asset or a customer outside the agent's customer access in the
 * words of one that does not exist.
 */
function Start({ asset: assetId, customer, onSignedOut, ...form }: FormProps & Pick<Props, 'asset' | 'customer'>) {
  const { t } = useI18n()
  const customers = useLoad(loadCustomers, onSignedOut)
  const load = useCallback(async () => {
    if (!assetId) return null
    try {
      return await getAsset(assetId)
    } catch (error) {
      if (isNotFound(error)) return 'notFound'
      throw error
    }
  }, [assetId])
  const asset = useLoad(load, onSignedOut)
  const read = (customers.data !== null || customers.error !== null)
    && (!assetId || asset.data !== null || asset.error !== null)
  if ((assetId || customer) && !read) return <p className="empty" role="status">{t('bench.loading')}</p>
  const { fields, refused } = startOf({ customers: customers.data ?? [], customer, asset: asset.data })
  const given = typeof asset.data === 'object' ? asset.data : null
  const said = customers.data === null || refused === null ? null
    : refused === 'assetRetired' ? t('newTicket.refused.assetRetired', { name: given?.name ?? '' })
      : refused === 'assetOffboarded'
        ? t('newTicket.refused.assetOffboarded', { name: given?.name ?? '', customer: given?.customer_name ?? '' })
        : t(`newTicket.refused.${refused}`)
  return (
    <Form {...form} start={fields} customers={customers.data} onSignedOut={onSignedOut}
      said={<>
        {said && <p className="notice" role="status">{said}</p>}
        <Problem error={customers.error} />
        <Problem error={asset.error} />
      </>} />
  )
}

function Form({ start: startNow, customers, said, onTyped, onSending, onCancel, onOpened, onSignedOut }: FormProps & {
  /** What it opens with; read once. */
  start: NewTicketFields
  /** Those that get tickets; null while they are read, or when they could not be. */
  customers: CustomerEntry[] | null
  said: ReactNode
}) {
  const { t } = useI18n()
  const { allCustomers, can } = useSession()
  const action = useAction(onSignedOut)
  const [start] = useState(startNow)
  const [fields, setFields] = useState(start)
  const { customer, requester, title, topic, priority, note, assets } = fields
  // Setting a priority is working on tickets, also as one is opened; without it, it is normal. One
  // chosen before the agent's role changed stays in its field, for the core to refuse it in words.
  const setsPriority = can('tickets.work') || priority !== 'normal'
  const [takenOff, setTakenOff] = useState<string[]>([])
  // Counts the refusals, so that the topics and the assets offered are read again after one: what
  // was chosen may have been retired since.
  const [refusals, setRefusals] = useState(0)
  const id = useId()
  const titleField = useRef<HTMLInputElement>(null)
  useEffect(() => titleField.current?.focus(), [])

  const typed = somethingTyped(fields, start)
  useEffect(() => onTyped(typed), [onTyped, typed])
  const { busy } = action
  useEffect(() => onSending(busy), [onSending, busy])

  const set = (changed: Partial<NewTicketFields>) => setFields((now) => ({ ...now, ...changed }))
  function choose(chosen: string) {
    const next = forCustomer(fields, start, chosen)
    setFields(next.fields)
    setTakenOff(next.takenOff)
  }

  function submit(event: FormEvent) {
    event.preventDefault()
    if (busy || !customer || !title.trim()) return
    const asset_ids = assets.map((a) => a.id)
    let number = 0
    void action.run(async () => {
      number = await openTicket({
        customer_id: customer,
        title: title.trim(),
        requester_email: requester.trim() || null,
        note: note.trim() || null,
        topic_id: topic,
        priority: priority === 'normal' ? null : priority,
        asset_ids,
      })
    }).then((ok) => {
      if (ok) onOpened({ number, title: title.trim(), customer, topic, assets: asset_ids })
      else setRefusals((n) => n + 1)
    })
  }

  return (
    <form onSubmit={submit}>
      <div className="fields">
        {said}
        <label>
          {t('newTicket.customer')}
          <select required value={customer} disabled={!customers || busy} onChange={(e) => choose(e.target.value)}>
            <option value="">{customers ? t('customer.choose') : t('customer.loading')}</option>
            {customers?.map((c) => (
              <option key={c.id} value={c.id}>{c.is_help_desk ? t('customer.helpDesk', { name: c.name }) : c.name}</option>
            ))}
          </select>
        </label>
        <p className="taken-off" role="status">
          {takenOff.length > 0 && t('newTicket.takenOff', { count: takenOff.length, names: takenOff.join(', ') })}
        </p>
        <label>
          {t('newTicket.title')}
          <input required readOnly={busy} value={title} ref={titleField} onChange={(e) => set({ title: e.target.value })} />
        </label>
        <div>
          <label>
            {t('newTicket.requester')}
            <input type="email" readOnly={busy} value={requester} aria-describedby={`${id}-requester`}
              onChange={(e) => set({ requester: e.target.value })} />
          </label>
          <p className="hint" id={`${id}-requester`}>
            {t(start.requester && customer === start.customer ? 'newTicket.holderHint'
              : allCustomers ? 'newTicket.requesterHint' : 'newTicket.requesterHintLimited')}
          </p>
        </div>
        <div className="side-by-side">
          <div className="choice">
            <label htmlFor={`${id}-topic`}>{t('newTicket.topic')}</label>
            <TopicPicker key={refusals} id={`${id}-topic`} topic={topic ? { id: topic } : null} busy={busy}
              onChoose={(chosen) => {
                set({ topic: chosen })
                return Promise.resolve(true)
              }} onSignedOut={onSignedOut} />
          </div>
          {setsPriority && (
            <label>
              {t('ticket.priority')}
              <select value={priority} disabled={busy}
                onChange={(e) => set({ priority: priorities.find((p) => p === e.target.value) ?? 'normal' })}>
                {priorities.map((p) => <option key={p} value={p}>{t(`priority.${p}`)}</option>)}
              </select>
            </label>
          )}
        </div>
        <div>
          <label>
            {t('newTicket.note')}
            <textarea rows={4} readOnly={busy} value={note} placeholder={t('newTicket.notePlaceholder')} aria-describedby={`${id}-note`}
              onChange={(e) => set({ note: e.target.value })} />
          </label>
          <p className="hint" id={`${id}-note`}>{t('newTicket.noteHint')}</p>
        </div>
        <AssetFields key={`${customer} ${refusals}`} customer={customer} chosen={assets} busy={busy}
          onChange={(chosen) => set({ assets: chosen })} onSignedOut={onSignedOut} />
      </div>
      <footer>
        <Problem error={action.error} />
        <button type="button" onClick={onCancel}>{t('action.cancel')}</button>
        <WaitingButton type="submit" busy={busy} disabled={!customer || !title.trim()}>{t('newTicket.submit')}</WaitingButton>
      </footer>
    </form>
  )
}

/**
 * The assets the ticket is about, among the customer's active ones: a field for each, and an empty
 * one after them for another. A field put back to none takes its asset off.
 */
function AssetFields({ customer, chosen, busy, onChange, onSignedOut }: {
  /** '' while none is chosen, when there is nothing to choose from. */
  customer: string
  chosen: readonly AssetChoice[]
  /** While the ticket is on its way. */
  busy: boolean
  onChange: (chosen: AssetChoice[]) => void
  onSignedOut: () => void
}) {
  const { t } = useI18n()
  const id = useId()
  const load = useCallback(
    (): Promise<Asset[]> => (customer ? listCustomerAssets(customer) : Promise.resolve([])), [customer])
  const assets = useLoad(load, onSignedOut)
  // A retired asset gets no new links; one retired since it was chosen stays in its field, for the
  // agent to take it off after the core refused it.
  const left = assets.data?.filter((a) => !a.retired_at && !chosen.some((c) => c.id === a.id)) ?? []
  const more = chosen.length === 0 || (left.length > 0 && chosen.length < mostAssets)
  const none = !customer ? t('newTicket.assetsNoCustomer') : !assets.data ? t('links.loading')
    : left.length === 0 ? t('links.noAssetLeft') : t('newTicket.noAsset')

  function change(at: number, assetId: string) {
    const picked = left.find((a) => a.id === assetId)
    onChange([
      ...chosen.slice(0, at),
      ...(picked ? [{ id: picked.id, name: picked.name, kind: picked.kind }] : []),
      ...chosen.slice(at + 1),
    ])
  }

  return (
    <div className="choice">
      <label htmlFor={`${id}-0`}>{t('newTicket.assets')}</label>
      {[...chosen, ...(more ? [null] : [])].map((asset, at) => (
        <select key={at} id={`${id}-${at}`} aria-label={at > 0 ? t('newTicket.assetNumber', { number: at + 1 }) : undefined}
          value={asset?.id ?? ''} disabled={busy || (!asset && left.length === 0)} onChange={(e) => change(at, e.target.value)}>
          <option value="">{asset ? t('newTicket.noAsset') : none}</option>
          {[...(asset ? [asset] : []), ...left].map((a) => <option key={a.id} value={a.id}>{a.name} ({a.kind})</option>)}
        </select>
      ))}
      <Problem error={assets.error} />
    </div>
  )
}
