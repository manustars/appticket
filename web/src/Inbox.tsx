import { useEffect, useId, useRef, useState, type FormEvent } from 'react'
import {
  attachInboxMessage,
  discardInboxMessage,
  getInboxMessage,
  listCustomers,
  listInbox,
  openTicketFromInbox,
  Unauthorized,
  type CustomerEntry,
  type InboxMessage,
} from './api/client'
import { Card } from './Card'
import { DepartedMarker } from './DepartedMarker'
import { FollowedTicket } from './FollowedTicket'
import { useI18n } from './i18n/context'
import { InboxTimeLimitLine, TimeLimitTag } from './InboxTimeLimit'
import { ShortInstant } from './Instant'
import { PageHead } from './PageHead'
import { InboxProposal, type TriageDone } from './Proposals'
import { defaultFilters, ticketHref, ticketsHref } from './route'
import { useSession } from './session'
import { Tag } from './Tag'
import { useLoad } from './useAction'
import { usePoll } from './usePoll'

interface Props {
  /** Called after an action, so that what the bar counts follows it. */
  onChanged: () => void
  onSignedOut: () => void
}

/** What an action did; put into words when shown, so that it follows the language. */
type Done =
  | { kind: 'opened'; ticket: number; subject: string }
  | { kind: 'attached'; ticket: number }
  | { kind: 'discarded'; sender: string }

/** The core lists at most this many messages, the oldest: more may be waiting then. */
const listLimit = 200

export function Inbox({ onChanged: onChangedHere, onSignedOut }: Props) {
  const { t, rich, errorText } = useI18n()
  // Read by the page itself, so that no change made on a page left before it touches what it shows.
  const { data: messages, error: loadError, reload } = useLoad(listInbox, onSignedOut)
  // Mail is read every few seconds, so the list follows it.
  usePoll(reload)
  const onChanged = () => {
    void reload()
    onChangedHere()
  }
  const failed = loadError !== null && <p className="error" role="alert">{t('error.loadFailed')}</p>
  const [customers, setCustomers] = useState<CustomerEntry[] | null>(null)
  const [error, setError] = useState<unknown>(null)
  const { can, allCustomers } = useSession()
  const canSort = can('inbox.triage')
  // What the last action did, kept after its message has left the inbox.
  const [done, setDone] = useState<Done | null>(null)

  useEffect(() => {
    listCustomers().then(setCustomers, (e) => {
      if (e instanceof Unauthorized) onSignedOut()
      else setError(e)
    })
  }, [onSignedOut])

  function doneText(done: Done): string {
    switch (done.kind) {
      case 'opened':
        return t('inbox.opened', { number: done.ticket, subject: done.subject || t('inbox.noSubject') })
      case 'attached':
        return t('inbox.attached', { number: done.ticket })
      case 'discarded':
        return t('inbox.discarded', { sender: done.sender })
    }
  }

  const head = (
    <PageHead title={t('desk.inbox')}
      line={messages && messages.length > 0 && (messages.length < listLimit
        ? t('inbox.count', { count: messages.length })
        : t('inbox.countOldest', { limit: listLimit }))} />
  )
  if (messages === null) return <>{head}{failed}</>
  return (
    <div className="page inbox-page">
      {head}
      {failed}
      {error !== null && <p className="error" role="alert">{errorText(error)}</p>}
      {done && (
        <p className="done" role="status">
          {doneText(done)}{' '}
          {done.kind !== 'discarded' && (
            <a href={ticketHref(done.ticket)}>{t('inbox.goToTicket', { number: done.ticket })}</a>
          )}
        </p>
      )}
      {!canSort && messages.length > 0 && <p className="notice">{t('inbox.readOnly')}</p>}
      {messages.length > 0 && <InboxTimeLimitLine onSignedOut={onSignedOut} />}
      {messages.length === 0 ? (
        <Card>
          <p className="empty">{rich('inbox.empty', { link: (inner) => <a href={ticketsHref(defaultFilters)}>{inner}</a> })}</p>
          <p className="hint">{t(allCustomers ? 'inbox.emptyHint' : 'inbox.emptyHintLimited')}</p>
        </Card>
      ) : (
        <ul className="inbox">
          {messages.map((m) => (
            <li key={m.id}>
              <InboxItem message={m} customers={customers} canSort={canSort}
                onSignedOut={onSignedOut} onChanged={onChanged}
                onDone={(result) => { setDone(result); onChanged() }} />
            </li>
          ))}
        </ul>
      )}
    </div>
  )
}

type Action = 'open' | 'attach' | null
/** Typed into the ticket number: not a number a ticket can have. */
const notATicket = Symbol('not a ticket number')

/** One message waiting in the inbox, on a card with what can be done with it. */
function InboxItem({ message: m, customers, canSort, onDone, onChanged, onSignedOut }: {
  message: InboxMessage
  customers: CustomerEntry[] | null
  /** Whether the agent's role allows sorting the inbox; without it the message is only read. */
  canSort: boolean
  onDone: (result: Done) => void
  /** Something changed that leaves the message in the inbox, such as a discarded proposal. */
  onChanged: () => void
  onSignedOut: () => void
}) {
  const { t, rich, errorText } = useI18n()
  const [action, setAction] = useState<Action>(null)
  const [customerId, setCustomerId] = useState('')
  const [ticketNumber, setTicketNumber] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<unknown>(null)
  // Closing a form gives the keyboard back to the button that opened it.
  const openButton = useRef<HTMLButtonElement>(null)
  const attachButton = useRef<HTMLButtonElement>(null)
  const customerField = useRef<HTMLSelectElement>(null)
  const canOpen = !m.opening_needs_all_customers
  const sender = m.from_name ? `${m.from_name} <${m.from_address}>` : m.from_address
  /** Names the message for a screen reader, on its card and on each of the buttons all cards have. */
  const named = t('inbox.messageNamed', {
    subject: m.subject || t('inbox.noSubject'), sender: m.from_name || m.from_address,
  })

  // The customers may come after the form is opened: the keyboard goes to their field once it can
  // be used, if it is still on the button that opened the form.
  useEffect(() => {
    if (action === 'open' && customers && document.activeElement === openButton.current) customerField.current?.focus()
  }, [action, customers])

  async function run(work: () => Promise<Done>) {
    setBusy(true)
    setError(null)
    try {
      onDone(await work())
    } catch (e) {
      if (e instanceof Unauthorized) onSignedOut()
      else setError(e)
    } finally {
      setBusy(false)
    }
  }

  function open(event: FormEvent) {
    event.preventDefault()
    if (!customerId) return
    void run(async () => {
      const number = await openTicketFromInbox(m.id, customerId)
      return { kind: 'opened', ticket: number, subject: m.subject }
    })
  }

  function attach(event: FormEvent) {
    event.preventDefault()
    const number = Number(ticketNumber)
    if (!Number.isInteger(number) || number < 1) {
      setError(notATicket)
      return
    }
    void run(async () => {
      await attachInboxMessage(m.id, number)
      return { kind: 'attached', ticket: number }
    })
  }

  function discard() {
    if (!window.confirm(t('inbox.confirmDiscard', { sender }))) return
    void run(async () => {
      await discardInboxMessage(m.id)
      return { kind: 'discarded', sender }
    })
  }

  /** What an accepted proposal did, as the inbox's notice tells it. */
  function triageDone(done: TriageDone): Done {
    switch (done.kind) {
      case 'opened':
        return { kind: 'opened', ticket: done.ticket, subject: m.subject }
      case 'attached':
        return { kind: 'attached', ticket: done.ticket }
      case 'discarded':
        return { kind: 'discarded', sender }
    }
  }

  function choose(next: Action) {
    setAction(next)
    setError(null)
    // Not every browser gives the keyboard to a button that is clicked.
    if (next === 'open') openButton.current?.focus()
  }

  function cancel() {
    const opener = action === 'open' ? openButton : attachButton
    choose(null)
    opener.current?.focus()
  }

  return (
    <Card label={named} className="inbox-message">
      <div className="from">
        <span className="who">
          <span className="name">{m.from_name || m.from_address}</span>
          {m.from_name && <> &lt;{m.from_address}&gt;</>}
          {m.automatic && <> <Tag>{t('inbox.automatic')}</Tag></>}
          {m.departed_from && <DepartedMarker from={m.departed_from} />}
          {m.time_limit && <> <TimeLimitTag standing={m.time_limit} /></>}
        </span>
        <span className="when"><ShortInstant at={m.received_at} /></span>
      </div>
      <h2>{m.subject || t('inbox.noSubject')}</h2>
      {m.answers_closed && (
        <p className="answers">
          {rich('inbox.answersClosed', { ticket: <FollowedTicket followed={m.answers_closed} /> })}
        </p>
      )}
      <MessageText message={m} named={named} sender={sender} onSignedOut={onSignedOut} />

      {m.proposal && (
        <InboxProposal proposal={m.proposal} canOpenTicket={canOpen} named={named} sender={sender}
          onSignedOut={onSignedOut} onDiscarded={onChanged}
          onDone={(done) => onDone(triageDone(done))} />
      )}

      {canSort && !canOpen && <p className="hint">{t('inbox.cannotOpen')}</p>}
      {canSort && (
        <div className="actions">
          {canOpen && (
            <button ref={openButton} type="button" className={action === 'open' ? 'current' : ''}
              aria-expanded={action === 'open'} aria-label={t('inbox.openNamed', { message: named })}
              disabled={busy} onClick={() => choose(action === 'open' ? null : 'open')}>{t('inbox.open')}</button>
          )}
          <button ref={attachButton} type="button" className={action === 'attach' ? 'current' : ''}
            aria-expanded={action === 'attach'} aria-label={t('inbox.attachNamed', { message: named })}
            disabled={busy} onClick={() => choose(action === 'attach' ? null : 'attach')}>{t('inbox.attach')}</button>
          <button type="button" className="quiet" aria-label={t('inbox.discardNamed', { message: named })}
            disabled={busy} onClick={discard}>{t('inbox.discard')}</button>
        </div>
      )}

      {canSort && canOpen && action === 'open' && (
        <form className="inline-form" onSubmit={open} aria-label={t('inbox.openNamed', { message: named })}>
          <label>
            {t('inbox.customer')}
            <select ref={customerField} required value={customerId} disabled={!customers}
              onChange={(e) => setCustomerId(e.target.value)}>
              <option value="">{customers ? t('customer.choose') : t('customer.loading')}</option>
              {customers?.map((c) => (
                <option key={c.id} value={c.id}>{c.is_help_desk ? t('customer.helpDesk', { name: c.name }) : c.name}</option>
              ))}
            </select>
          </label>
          <button type="submit" disabled={busy || !customerId}>{t('inbox.openSubmit')}</button>
          <button type="button" className="quiet" disabled={busy} onClick={cancel}>{t('inbox.cancel')}</button>
        </form>
      )}
      {canSort && action === 'attach' && (
        <form className="inline-form" onSubmit={attach} aria-label={t('inbox.attachNamed', { message: named })}>
          <label>
            {t('inbox.ticketNumber')}
            <input type="number" min={1} step={1} required autoFocus inputMode="numeric"
              value={ticketNumber} onChange={(e) => setTicketNumber(e.target.value)} />
          </label>
          <button type="submit" disabled={busy || !ticketNumber}>{t('inbox.attachSubmit')}</button>
          <button type="button" className="quiet" disabled={busy} onClick={cancel}>{t('inbox.cancel')}</button>
        </form>
      )}
      {error !== null && (
        <p className="error" role="alert">{error === notATicket ? t('inbox.notATicket') : errorText(error)}</p>
      )}
    </Card>
  )
}

/**
 * The message's text: the preview the list has and, when there is more, a button that opens the
 * whole of it below. It is read once, when the agent first opens it: a message's text never
 * changes, so the list's refreshes neither close it nor read it again.
 */
function MessageText({ message: m, named, sender, onSignedOut }: {
  message: InboxMessage
  /** The message in words, for the button's name. */
  named: string
  sender: string
  onSignedOut: () => void
}) {
  const { t, errorText } = useI18n()
  const [whole, setWhole] = useState<string | null>(null)
  const [open, setOpen] = useState(false)
  const [loading, setLoading] = useState(false)
  const [error, setError] = useState<unknown>(null)
  const id = useId()

  // Some messages have no text, as one without a usable sender.
  if (!m.preview) return null
  if (!m.preview_is_cut) return <p className="body">{m.preview}</p>

  async function toggle() {
    if (loading) return
    setError(null)
    if (open || whole !== null) {
      setOpen(!open)
      return
    }
    setLoading(true)
    try {
      setWhole((await getInboxMessage(m.id)).body_text)
      setOpen(true)
    } catch (e) {
      if (e instanceof Unauthorized) onSignedOut()
      else setError(e)
    } finally {
      setLoading(false)
    }
  }

  return (
    <>
      {open ? (
        // It scrolls when long, so it takes the focus for the keyboard to scroll it.
        <div id={id} className="body whole" role="region" tabIndex={0}
          aria-label={t('inbox.wholeText', { sender })}>{whole}</div>
      ) : (
        <p className="body">{m.preview}…</p>
      )}
      <p className="read-whole">
        <button type="button" className="link" aria-expanded={open} aria-controls={open ? id : undefined}
          aria-label={t(open ? 'inbox.showPreviewNamed' : 'inbox.showWholeNamed', { message: named })}
          onClick={() => void toggle()}>{t(open ? 'inbox.showPreview' : 'inbox.showWhole')}</button>
        <span role="status">{loading && t('inbox.loadingWhole')}</span>
      </p>
      {error !== null && <p className="error" role="alert">{errorText(error)}</p>}
    </>
  )
}
