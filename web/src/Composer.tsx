// The open ticket's composer, at the bottom of its conversation (.composer in index.css): a reply or
// an internal note, the drafts add-ons offer, the state the ticket goes to and what sends it.
import { useEffect, useId, useLayoutEffect, useRef, useState, type FormEvent, type KeyboardEvent, type ReactNode } from 'react'
import { addNote, reply, Unauthorized, type DraftMode, type TicketDetail, type TicketState } from './api/client'
import {
  canSend, isSendKey, replyPossible, replyTo, solutionNotice, thenOf, thenStates, type MayWrite,
} from './composerRules'
import type { SaveState } from './drafts'
import { useI18n } from './i18n/context'
import { ReplyDrafts } from './Proposals'
import { Segmented } from './Segmented'
import { waitingWords } from './waitingWords'

const strong = (inner: ReactNode) => <strong>{inner}</strong>

/** Asks the composer to put the caret at the end of its text; `seq` tells one request from the next. */
export interface CaretRequest {
  seq: number
  focus: boolean
}

/** The tallest the composer grows before it scrolls, in px. */
const composerMaxHeight = () => Math.min(window.innerHeight * 0.6, 520)

export function Composer({
  ticket, mayWrite, mayResolve, body, mode, then: pickedState, wasNote, wasReply, draftFrom, caretAsked, saveState, onBody, onChoose, onThen,
  onLeave, onBeforeSend, onSendFailed, onDone, onTakeDraft, onChanged, onSignedOut,
}: {
  ticket: TicketDetail
  /** What the agent's role lets them write; the composer is shown only when one of them is possible. */
  mayWrite: MayWrite
  /** Whether the agent can write the solution the ticket is resolved with. */
  mayResolve: boolean
  body: string
  /** What it writes (`composerMode`). */
  mode: DraftMode
  /** The state the agent chose for the ticket once the text is sent; null until they do. */
  then: TicketState | null
  /** It writes a reply with a text that is an internal note (`noteInReply`). */
  wasNote: boolean
  /** It writes a note with a text begun as a reply, as the help desk sends no mail (`replyInNote`). */
  wasReply: boolean
  /** The add-on whose accepted draft reply is in the composer, not sent yet, as agents read it. */
  draftFrom: string | null
  /** A new request puts the caret after the text, and maybe brings the composer into view with the focus. */
  caretAsked: CaretRequest | null
  /** Whether the text is saved as the agent's draft. */
  saveState: SaveState
  onBody: (body: string) => void
  onChoose: (mode: DraftMode) => void
  onThen: (then: TicketState | null) => void
  /** The composer lost the focus: save the draft now. */
  onLeave: () => void
  /**
   * Holds the draft while the text is sent, until it is done or failed; resolves once no save of it
   * is on its way, which would land after the text is sent.
   */
  onBeforeSend: () => Promise<void>
  /** The text was not sent, and is a draft still. */
  onSendFailed: () => void
  /** Sent; `mode` is what was sent. */
  onDone: (mode: DraftMode) => void
  /** An add-on's draft reply the agent uses, with the add-on's name as agents read it. */
  onTakeDraft: (addon: string, body: string) => void
  /** Called after an add-on's draft is used or discarded: reads the ticket again. */
  onChanged: () => Promise<void>
  onSignedOut: () => void
}) {
  const { t, rich, locale, errorText } = useI18n()
  const requester = ticket.requester
  // The address the agent picked, on a ticket the requester has not written on.
  const [pickedTo, setPickedTo] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  // The same, known at once: a second press of the keys can come before the next render.
  const sending = useRef(false)
  // An add-on's draft is on its way into the text: a send now would take it away with the text.
  const [taking, setTaking] = useState(false)
  const [error, setError] = useState<unknown>(null)
  // Sending was asked for with nothing written: said until something is.
  const [nothingToSend, setNothingToSend] = useState(false)
  const id = useId()
  // Without a requester there is nobody to reply to, and a closed ticket gets no more replies.
  const closed = ticket.state === 'closed'
  const canReply = replyPossible(ticket, mayWrite)
  const offered = thenStates(ticket, mode, mayResolve)
  const then = thenOf(pickedState, offered)
  const solution = solutionNotice(ticket, mode, pickedState)
  const notice = [solution !== null && t(`composer.solution.${solution}`), wasNote && t('composer.wasNote'),
    wasReply && t('composer.wasReply')].filter(Boolean).join(' ')
  const noticed = notice ? `${id}-solution ` : ''
  // The notice that came as the keyboard was put on the text, which is read with it: any other is said
  // on its own, as it comes from the buttons and the state below, or from the ticket while one types.
  const [readWithText, setReadWithText] = useState({ seq: 0, notice: '' })
  const asked = caretAsked?.focus ? caretAsked.seq : 0
  if (asked > readWithText.seq) setReadWithText({ seq: asked, notice })
  else if (readWithText.notice && readWithText.notice !== notice) setReadWithText({ ...readWithText, notice: '' })
  const to = replyTo(requester, pickedTo)
  // Without a requester, a reply goes to each key requester of the customer, at their contact address.
  const keyContacts = requester ? [] : (ticket.key_requesters ?? []).map((k) => k.contact_address)
  const addressed = requester ? to !== null : keyContacts.length > 0
  // A reply goes to the key requesters: the composer says so instead of naming the requester.
  const toKeys = !requester && keyContacts.length > 0
  // The requester has not written on the ticket and has several addresses: the agent picks one.
  const pickAddress = mode === 'reply' && !!requester && !requester.reply_to && requester.addresses.length > 1

  // Another reason the ticket waits for, which a reply that leaves it waiting replaces: an agreed date
  // is lost with it, and the bench would no longer say that it has come or passed.
  const replaced = mode === 'reply' && then === 'waiting' && ticket.waiting_reason !== 'customer' ? waitingWords(ticket, { t, locale }) : null

  const form = useRef<HTMLFormElement>(null)
  const textarea = useRef<HTMLTextAreaElement>(null)

  // The text area grows with what is in it, so that a long draft shows whole, up to a limit.
  useLayoutEffect(() => {
    const area = textarea.current
    if (!area) return
    area.style.height = 'auto'
    const borders = area.offsetHeight - area.clientHeight
    area.style.height = `${Math.min(area.scrollHeight + borders, composerMaxHeight())}px`
  }, [body, mode])

  useEffect(() => {
    const area = textarea.current
    if (!caretAsked || !area) return
    if (caretAsked.focus) {
      area.scrollIntoView({ block: 'center' })
      area.focus()
    }
    // Typing goes on after the draft; the text stays scrolled to its start, greeting in view.
    area.setSelectionRange(area.value.length, area.value.length)
    area.scrollTop = 0
  }, [caretAsked])

  async function submit(event: FormEvent) {
    event.preventDefault()
    if (!canSend({ sending: sending.current || taking, body, mode, addressed })) {
      if (!sending.current && !taking && !body.trim()) setNothingToSend(true)
      return
    }
    sending.current = true
    setBusy(true)
    setError(null)
    setNothingToSend(false)
    try {
      await onBeforeSend()
      if (mode === 'reply') await reply(ticket.number, body, then ?? 'waiting', requester && !requester.reply_to ? to : null)
      else await addNote(ticket.number, body, then === 'resolved')
      onBody('')
      onDone(mode)
    } catch (e) {
      onSendFailed()
      if (e instanceof Unauthorized) onSignedOut()
      else setError(e)
    } finally {
      sending.current = false
      setBusy(false)
    }
  }

  function sendWithKeys(event: KeyboardEvent) {
    // From the text and the fields around it; on a button the keys press the button.
    const field = event.target instanceof HTMLTextAreaElement || event.target instanceof HTMLSelectElement
    if (!field || !isSendKey(event.nativeEvent)) return
    event.preventDefault()
    // As the button does: an address still to choose is asked for by the browser, on its field.
    form.current?.requestSubmit()
  }

  return (
    <form className={`composer ${mode}`} onSubmit={submit} onKeyDown={sendWithKeys} ref={form}>
      {/* Held while sending: the text on its way stays what it is. */}
      <Segmented label={t('composer.modes')} value={mode} onChange={onChoose} segments={[
        { value: 'reply', label: t(toKeys ? 'composer.replyKeyRequesters' : 'composer.reply'), disabled: !canReply || busy },
        { value: 'note', label: t('composer.note'), disabled: !mayWrite.note || busy },
      ]} />
      <p className="mode-hint" id={`${id}-hint`}>
        {mode === 'reply' && requester
          ? requester.reply_to
            ? rich('composer.hintReplyWroteFrom', { email: requester.reply_to, strong })
            : to
              ? rich('composer.hintReply', { email: to, strong })
              : t('composer.hintPickAddress')
          : mode === 'reply'
            ? rich('composer.hintReplyKeyRequesters', {
              customer: ticket.customer.name, addresses: keyContacts.join(', '), strong,
            })
            : closed
              ? t('composer.hintClosed')
              : (requester || keyContacts.length > 0) && !ticket.can_send_mail
                ? t('composer.hintNoMail')
                : requester || keyContacts.length > 0
                ? rich('composer.hintNote', { strong })
                : t('composer.hintNoRequester')}
      </p>
      {pickAddress && requester && (
        <label className="reply-to">
          {t('composer.to')}{' '}
          <select value={to ?? ''} required onChange={(e) => setPickedTo(e.target.value)}>
            {!to && <option value="" disabled>{t('composer.chooseAddress')}</option>}
            {requester.addresses.map((a) => <option key={a} value={a}>{a}</option>)}
          </select>
        </label>
      )}
      <ReplyDrafts ticket={ticket} usable={canReply} held={busy} draftInUse={body.trim() !== ''} onTaking={setTaking} onUse={(addon, text) => {
          setNothingToSend(false)
          onTakeDraft(addon, text)
        }}
        onDiscarded={() => textarea.current?.focus()} onChanged={onChanged} onSignedOut={onSignedOut} />
      {draftFrom && mode === 'reply' && (
        <p className="draft-notice" role="status">
          {rich('proposals.draftReady', { addon: draftFrom, strong })}
        </p>
      )}
      <label className="visually-hidden" htmlFor={`${id}-body`}>
        {mode === 'reply' ? t(toKeys ? 'composer.replyKeyRequestersLabel' : 'composer.replyLabel') : t('composer.noteLabel')}
      </label>
      {/* Read with the text and with the state it is sent with, once the keyboard is on one of them. */}
      {notice && <p className="solution-notice" id={`${id}-solution`}>{notice}</p>}
      {/* Always in the page, so that screen readers hear the notice when it comes by itself. */}
      <p className="visually-hidden" role="status">{notice === readWithText.notice ? '' : notice}</p>
      {/* Read-only while it is sent: what was typed meanwhile would go away with the text. */}
      <textarea ref={textarea} id={`${id}-body`} rows={5} value={body} readOnly={busy} aria-describedby={`${noticed}${id}-hint`}
        placeholder={mode === 'reply' ? t(toKeys ? 'composer.replyKeyRequestersPlaceholder' : 'composer.replyPlaceholder') : t('composer.notePlaceholder')}
        onChange={(e) => {
          setNothingToSend(false)
          onBody(e.target.value)
        }} onBlur={onLeave} />
      {/* Always in the page, so that screen readers hear its words when they come. */}
      <p className="nothing-to-send" role="status">{nothingToSend && !body.trim() ? t('composer.nothingToSend') : ''}</p>
      {error !== null && <p className="error" role="alert">{errorText(error)}</p>}
      {replaced !== null && (
        <p className="hint" id={`${id}-replaced`}>{t('composer.thenForCustomer', { reason: replaced })}</p>
      )}
      <div className="composer-foot">
        {saveState?.kind === 'failed' ? (
          <span className="draft-status error" role="alert">
            {t('composer.draftNotSaved', { error: errorText(saveState.error) })}
          </span>
        ) : (
          <span className="draft-status">
            {t(!saveState ? 'composer.draftsSaved' : saveState.kind === 'saving' ? 'composer.draftSaving' : 'composer.draftSaved')}
          </span>
        )}
        {offered.length > 1 && (
          <label>
            {t('composer.then')}{' '}
            <select value={then ?? ''} aria-describedby={`${noticed}${replaced === null ? '' : `${id}-replaced`}` || undefined} onChange={(e) => onThen((e.target.value || null) as TicketState | null)}>
              {offered.map((s) => <option key={s} value={s ?? ''}>{t(s === null ? 'composer.thenAsItIs' : `state.${s}`)}</option>)}
            </select>
          </label>
        )}
        <button type="submit" disabled={!canSend({ sending: busy || taking, body, mode, addressed })}
          aria-keyshortcuts="Control+Enter Meta+Enter">
          {mode !== 'reply'
            ? t('composer.addNote')
            : requester ? t('composer.send') : t('composer.sendToKeyRequesters', { count: keyContacts.length })}
          <kbd aria-hidden="true">{t('composer.sendKey')}</kbd>
        </button>
      </div>
    </form>
  )
}
