// The card of the ticket's own details, in its context: how it came to be, and its customer, from
// which it is moved to the right one.
import { useCallback, useEffect, useId, useRef, useState, type FormEvent } from 'react'
import {
  listCustomers,
  listCustomerServices,
  moveTicket,
  type CustomerEntry,
  type Moved,
  type Service,
  type TicketDetail,
} from './api/client'
import { Card } from './Card'
import { customersToMoveTo, mayMove } from './contextRules'
import { useI18n } from './i18n/context'
import { useMovePreview } from './movePreview'
import { RequesterMoveWarnings, UnlinkWarning } from './MoveWarnings'
import { originWords } from './origin'
import { Problem } from './Problem'
import { useSession } from './session'
import { useLoad } from './useAction'
import { useRefusal } from './useRefusal'

/** No customers to choose from: the ticket is not the agent's to move. */
const noCustomers = () => Promise.resolve(null)

export function TicketDetails({ ticket, busy, onChange, keepKeyboard, onSignedOut }: {
  ticket: TicketDetail
  /** While a change of the ticket is under way. */
  busy: boolean
  /** Runs a change and reloads the ticket; returns whether it succeeded, and shows why not with `show`. */
  onChange: (action: () => Promise<void>, show: (error: unknown) => void) => Promise<boolean>
  /** Sends the keyboard to the first of `parts` still there, when what it was on went away. */
  keepKeyboard: (...parts: (HTMLElement | null)[]) => void
  onSignedOut: () => void
}) {
  const { t, formatTime } = useI18n()
  const session = useSession()
  const customers = useLoad<CustomerEntry[] | null>(mayMove(ticket, session) ? listCustomers : noCustomers, onSignedOut)
  const others = customersToMoveTo(ticket, session, customers.data)
  const movable = others.length > 0
  const [moving, setMoving] = useState(false)
  // Closed meanwhile, or no longer the agent's to move: the form goes.
  if (moving && !movable) setMoving(false)
  // What the last move did: how many tickets it took along, how many links it removed.
  const [moved, setMoved] = useState<Moved | null>(null)
  const [error, setError] = useState<unknown>(null)
  const refusal = useRefusal(error, ticket, movable)
  const card = useRef<HTMLElement>(null)
  const changeButton = useRef<HTMLButtonElement>(null)
  const formId = useId()
  // However the form went, the keyboard that was in it goes back to its button, or to the card.
  const wasMoving = useRef(false)
  useEffect(() => {
    if (wasMoving.current && !moving) keepKeyboard(changeButton.current, card.current)
    wasMoving.current = moving
  }, [moving, keepKeyboard])

  async function move(customerId: string, requester: 'move' | 'remove', pressed: HTMLElement | null) {
    let result: Moved | null = null
    const ok = await onChange(async () => {
      result = await moveTicket(ticket.number, customerId, requester)
    }, setError)
    if (ok) {
      setMoving(false)
      setMoved(result)
    } else {
      keepKeyboard(pressed, card.current)
    }
  }

  function cancel() {
    setMoving(false)
    setError(null)
  }

  return (
    <Card title={t('ticket.details')} ref={card}>
      <dl className="label-values">
        <div>
          <dt>{t('ticket.opened')}</dt>
          <dd className="when">{formatTime(ticket.created_at)} {originWords(ticket, t)}</dd>
        </div>
        {/* A requester has a card of their own. */}
        {!ticket.requester && (
          <div>
            <dt>{t('ticket.requester')}</dt>
            <dd><span className="muted">{t('ticket.noRequester')}</span></dd>
          </div>
        )}
        <div>
          <dt>{t('ticket.customer')}</dt>
          <dd>
            {ticket.customer.name}{' '}
            {movable && (
              <button type="button" className="link" ref={changeButton} disabled={busy}
                aria-expanded={moving} aria-controls={moving ? formId : undefined}
                onClick={() => (moving ? cancel() : setMoving(true))}>
                {t('ticket.changeCustomer')}
              </button>
            )}
          </dd>
        </div>
      </dl>
      {moving && (
        <MoveCustomer ticket={ticket} formId={formId} others={others} busy={busy} onCancel={cancel}
          onMove={move} onSignedOut={onSignedOut} />
      )}
      {moved !== null && (
        <p className="done" role="status">
          {moved.moved > 1 ? t('ticket.movedWithRequester', { count: moved.moved }) : t('ticket.moved')}
          {moved.unlinked > 0 && <> {t('ticket.unlinked', { count: moved.unlinked })}</>}
        </p>
      )}
      <Problem error={refusal ?? customers.error} />
    </Card>
  )
}

/** Moves the ticket to the right customer, and says what happens to the requester. */
function MoveCustomer({ ticket, formId, others, busy, onCancel, onMove, onSignedOut }: {
  ticket: TicketDetail
  formId: string
  /** The customers it can be moved to. */
  others: CustomerEntry[]
  busy: boolean
  onCancel: () => void
  /** `pressed` is the button that asked for it. */
  onMove: (customerId: string, requester: 'move' | 'remove', pressed: HTMLElement | null) => Promise<void>
  onSignedOut: () => void
}) {
  const { t, errorText } = useI18n()
  const [customerId, setCustomerId] = useState('')
  const [requesterMove, setRequesterMove] = useState<'move' | 'remove'>('move')
  const id = useId()
  const first = useRef<HTMLSelectElement>(null)
  const submitButton = useRef<HTMLButtonElement>(null)
  useEffect(() => first.current?.focus(), [])
  const requester = ticket.requester
  const otherTickets = requester ? requester.ticket_count - 1 : 0
  // A requester who moves too takes their other tickets along, with those tickets' links, and
  // leaves their site.
  const withRequester = !!requester && requesterMove === 'move'
  const linked = ticket.assets.length + ticket.services.length > 0
  // What the chosen customer uses decides which linked services stay.
  const loadUsed = useCallback(
    (): Promise<Service[]> =>
      (linked && customerId && !withRequester ? listCustomerServices(customerId) : Promise.resolve([])),
    [linked, customerId, withRequester])
  const used = useLoad(loadUsed, onSignedOut)
  const preview = useMovePreview(withRequester && requester ? requester.id : null, customerId, onSignedOut)
  const target = others.find((c) => c.id === customerId)
  // What the move unlinks, once the chosen customer's services (or the requester's preview) are in.
  const unlinks = !target ? null
    : withRequester
      ? preview.data
      : (used.data
        ? { assets: ticket.assets, services: ticket.services.filter((s) => !used.data?.some((u) => u.id === s.id)) }
        : null)
  const error = used.error ?? preview.error

  function submit(event: FormEvent) {
    event.preventDefault()
    if (customerId) void onMove(customerId, requesterMove, submitButton.current)
  }

  return (
    <form className="move" id={formId} onSubmit={submit}>
      <label htmlFor={`${id}-customer`}>{t('move.to')}</label>
      <select id={`${id}-customer`} ref={first} value={customerId} onChange={(e) => setCustomerId(e.target.value)}>
        <option value="">{t('customer.choose')}</option>
        {others.map((c) => (
          <option key={c.id} value={c.id}>{c.is_help_desk ? t('customer.helpDesk', { name: c.name }) : c.name}</option>
        ))}
      </select>
      {requester && (
        <fieldset>
          <legend>{t('move.requesterBelongs', { email: requester.email, customer: ticket.customer.name })}</legend>
          <label>
            <input type="radio" name={`${id}-requester`} checked={requesterMove === 'move'}
              onChange={() => setRequesterMove('move')} />
            {otherTickets > 0
              ? t('move.requesterTooWithTickets', { count: otherTickets })
              : t('move.requesterToo')}
          </label>
          <label>
            <input type="radio" name={`${id}-requester`} checked={requesterMove === 'remove'}
              onChange={() => setRequesterMove('remove')} />
            {t('move.requesterStays', { customer: ticket.customer.name })}
          </label>
        </fieldset>
      )}
      {withRequester && target && preview.data && (
        <RequesterMoveWarnings preview={preview.data} from={ticket.customer.name} to={target.name}
          heading={otherTickets > 0 ? t('move.willUnlinkWithRequester') : t('move.willUnlink')} />
      )}
      {!withRequester && target && unlinks && (
        <UnlinkWarning from={ticket.customer.name} to={target.name} assets={unlinks.assets}
          services={unlinks.services} heading={t('move.willUnlink')} />
      )}
      {target && unlinks ? (
        linked && unlinks.assets.length + unlinks.services.length === 0 && (
          <div className="warning" role="note"><p>{t('move.keepsLinks', { customer: target.name })}</p></div>
        )
      ) : linked && (
        <div className="warning" role="note">
          <p>{t('move.linksWarning', { customer: ticket.customer.name })}</p>
        </div>
      )}
      {error !== null && <p className="error" role="alert">{errorText(error)}</p>}
      <div className="move-foot">
        <button type="button" onClick={onCancel}>{t('move.cancel')}</button>
        <button type="submit" ref={submitButton} disabled={busy || !customerId}>{t('move.submit')}</button>
      </div>
    </form>
  )
}
