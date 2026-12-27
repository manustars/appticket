import { useEffect, useId, useRef, useState, type FormEvent, type ReactNode } from 'react'
import { listCustomers, openTicket } from './api/client'
import { useI18n } from './i18n/context'
import { Problem } from './Problem'
import { go, ticketHref } from './route'
import { useSession } from './session'
import { TopicPicker } from './TopicPicker'
import { useAction, useLoad } from './useAction'

const loadCustomers = () => listCustomers()

interface Common {
  onCancel: () => void
  /** The form opened its ticket, and goes to it next. */
  onOpened?: () => void
  onSignedOut: () => void
}

/** Opens a ticket by hand, e.g. after a phone call, for a customer the agent chooses, then shows it. */
export function NewTicket({ customerId: initial, asked, onCancel, onOpened, onSignedOut }: Common & {
  /** The customer to start from, if any; ignored unless it can get tickets. */
  customerId: string
  /** Changes each time the form is asked for, also while it is open: it then takes the keyboard. */
  asked: number
}) {
  const { t } = useI18n()
  const customers = useLoad(loadCustomers, onSignedOut)
  const [chosen, setChosen] = useState(initial)
  // Only a customer that gets tickets can be chosen; an offboarded one from the filter is dropped.
  const customerId = customers.data?.some((c) => c.id === chosen) ? chosen : ''
  return (
    <TicketForm customerId={customerId} asked={asked} loadError={customers.error} onCancel={onCancel} onOpened={onOpened}
      onSignedOut={onSignedOut}
      chooser={
        <label>
          {t('newTicket.customer')}
          <select required value={customerId} disabled={!customers.data}
            onChange={(e) => setChosen(e.target.value)}>
            <option value="">{customers.data ? t('customer.choose') : t('customer.loading')}</option>
            {customers.data?.map((c) => (
              <option key={c.id} value={c.id}>{c.is_help_desk ? t('customer.helpDesk', { name: c.name }) : c.name}</option>
            ))}
          </select>
        </label>
      } />
  )
}

/** The asset a ticket is opened on, from its page. */
export interface TicketAsset {
  id: string
  name: string
  customerId: string
  customerName: string
  /** Its holder's address, the requester to start from; null when nobody holds it. */
  holderAddress: string | null
}

/**
 * Opens a ticket on an asset, from its page: of the asset's customer, which is not chosen (the
 * core says so if it no longer gets tickets), with the asset linked as it is opened and its holder,
 * if any, as the requester to start from.
 */
export function NewTicketOnAsset({ asset, onCancel, onSignedOut }: Common & { asset: TicketAsset }) {
  const { t } = useI18n()
  return (
    <TicketForm customerId={asset.customerId} assetIds={[asset.id]} holder={asset.holderAddress ?? ''}
      onCancel={onCancel} onSignedOut={onSignedOut}
      fixed={
        <dl className="label-values">
          <div><dt>{t('newTicket.customer')}</dt><dd>{asset.customerName}</dd></div>
          <div><dt>{t('newTicket.asset')}</dt><dd>{asset.name}</dd></div>
        </dl>
      } />
  )
}

/** The form of a new ticket, for the customer `customerId` ('' while none is chosen). */
function TicketForm({ customerId, asked = 1, assetIds = [], holder = '', fixed, chooser, loadError = null, onCancel, onOpened, onSignedOut }: Common & {
  customerId: string
  /** The title takes the keyboard when it changes, as when the form opens. */
  asked?: number
  /** The assets linked as the ticket is opened. */
  assetIds?: string[]
  /** The address of the holder of the asset it is opened on: the requester to start from. */
  holder?: string
  /** What is given and not chosen, above the fields. */
  fixed?: ReactNode
  /** The field choosing the customer, beside the title. */
  chooser?: ReactNode
  /** Why what the fields choose from could not be loaded. */
  loadError?: unknown
}) {
  const { t } = useI18n()
  const { allCustomers } = useSession()
  const action = useAction(onSignedOut)
  const [title, setTitle] = useState('')
  const [email, setEmail] = useState(holder)
  const [note, setNote] = useState('')
  const [topicId, setTopicId] = useState<string | null>(null)
  // Counts the refusals, so that the topic's fields read the list again after one: the topic may
  // have been retired since the list was read.
  const [refusals, setRefusals] = useState(0)
  const id = useId()
  const titleField = useRef<HTMLInputElement>(null)
  useEffect(() => titleField.current?.focus(), [asked])

  function submit(event: FormEvent) {
    event.preventDefault()
    if (!customerId || !title.trim()) return
    let number = 0
    void action.run(async () => {
      number = await openTicket({
        customer_id: customerId,
        title: title.trim(),
        requester_email: email.trim() || null,
        note: note.trim() || null,
        asset_ids: assetIds,
        topic_id: topicId,
      })
    }).then((ok) => {
      if (ok) {
        onOpened?.()
        go(ticketHref(number))
      } else setRefusals((n) => n + 1)
    })
  }

  return (
    <section className="panel new-ticket-form" aria-labelledby={`${id}-title`}>
      <h2 id={`${id}-title`}>{t('tickets.new')}</h2>
      <form className="stacked" onSubmit={submit}>
        {fixed}
        <div className="inline-form">
          {chooser}
          <label className="wide">
            {t('newTicket.title')}
            <input required value={title} ref={titleField} onChange={(e) => setTitle(e.target.value)} />
          </label>
        </div>
        <div className="topic-field">
          <label htmlFor={`${id}-topic`}>{t('newTicket.topic')}</label>
          <TopicPicker key={refusals} id={`${id}-topic`} topic={topicId ? { id: topicId } : null} busy={action.busy}
            onChoose={(chosen) => {
              setTopicId(chosen)
              return Promise.resolve(true)
            }} onSignedOut={onSignedOut} />
        </div>
        <label>
          {t('newTicket.requester')}
          <input type="email" value={email} aria-describedby={`${id}-requester`}
            onChange={(e) => setEmail(e.target.value)} />
        </label>
        <p className="hint" id={`${id}-requester`}>
          {t(holder ? 'newTicket.holderHint' : allCustomers ? 'newTicket.requesterHint' : 'newTicket.requesterHintLimited')}
        </p>
        <label>
          {t('newTicket.note')}
          <textarea rows={4} value={note} placeholder={t('newTicket.notePlaceholder')} aria-describedby={`${id}-note`}
            onChange={(e) => setNote(e.target.value)} />
        </label>
        <p className="hint" id={`${id}-note`}>{t('newTicket.noteHint')}</p>
        <Problem error={loadError ?? action.error} />
        <div className="move-foot">
          <button type="button" onClick={onCancel}>{t('action.cancel')}</button>
          <button type="submit" disabled={action.busy || !customerId || !title.trim()}>{t('newTicket.submit')}</button>
        </div>
      </form>
    </section>
  )
}
