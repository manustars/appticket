// The cards of what a ticket refers to, in its context: the closed ticket it follows and those that
// follow it, the services among those its customer uses, its parent or its children, and announcements.
// The first two are drawn when there is such a ticket; when the others are, and what each lets the
// agent do, is in contextRules.ts. Its assets are linked and unlinked where they
// show (AssetsOnTicket.tsx).
import { useCallback, useId, useRef, useState, type FormEvent, type ReactNode, type RefObject } from 'react'
import { flushSync } from 'react-dom'
import {
  announce,
  clearParent,
  linkTicketService,
  listCustomerServices,
  Refused,
  resolveChildren,
  setParent,
  unlinkTicketService,
  type Service,
  type TicketDetail,
} from './api/client'
import { Card } from './Card'
import { cardStays, contextActions, contextCards, servicesCard, servicesLeft } from './contextRules'
import { FollowedTicket } from './FollowedTicket'
import { useI18n } from './i18n/context'
import { Problem } from './Problem'
import { TicketStateMark } from './StateMark'
import { ticketHref } from './route'
import { useSession } from './session'
import { useAction, useLoad } from './useAction'
import { useRefusal } from './useRefusal'

/**
 * Called after a change: reloads the ticket and the lists. When what the keyboard was on went away
 * with it, the keyboard goes on from the first of `parts` that is still there.
 */
type OnChanged = (...parts: (HTMLElement | null)[]) => Promise<void>

interface Props {
  ticket: TicketDetail
  onChanged: OnChanged
  onSignedOut: () => void
}

/** Nothing to choose from: the links of a closed ticket do not change. */
const nothing = () => Promise.resolve([])

/** The button a form was sent with. */
const pressedIn = (event: FormEvent) => (event.nativeEvent as SubmitEvent).submitter

/**
 * The changes made from a card, which offers them now or not (`offered`): why the last one was
 * refused, while that is worth saying, and whether the card is drawn, `ofItsOwn` being whether it has
 * something to show or to do, and `result` whether it says what was done.
 */
function useCardAction(ticket: TicketDetail, ofItsOwn: boolean, offered: boolean, result: boolean, onSignedOut: () => void) {
  const action = useAction(onSignedOut)
  const refusal = useRefusal(action.error, ticket, offered)
  return { ...action, error: refusal, drawn: cardStays(ofItsOwn, { underWay: action.busy, result, refusal }) }
}

/** The closed ticket this one follows, and, on a closed ticket, those that follow it. */
export function TicketFollows({ ticket }: { ticket: TicketDetail }) {
  const { t } = useI18n()
  return (
    <>
      {ticket.follows && (
        <Card title={t('ticket.follows')}>
          <p className="wraps"><FollowedTicket followed={ticket.follows} /></p>
        </Card>
      )}
      {ticket.followed_by.length > 0 && (
        <Card title={t('ticket.followedBy')}>
          <ul className="items wraps">
            {ticket.followed_by.map((following) => (
              <li key={following.number}><FollowedTicket followed={following} /></li>
            ))}
          </ul>
        </Card>
      )}
    </>
  )
}

export function TicketServices({ ticket, onChanged, onSignedOut }: Props) {
  const { t } = useI18n()
  const session = useSession()
  const { linkServices: changeable } = contextActions(ticket, session)
  const customerId = ticket.customer.id
  const load = useCallback(
    (): Promise<Service[]> => (changeable ? listCustomerServices(customerId) : nothing()), [changeable, customerId])
  const used = useLoad(load, onSignedOut)
  const left = servicesLeft(ticket, used.data ?? [])
  const ofItsOwn = servicesCard(ticket, session, left.length) || used.error !== null
  const action = useCardAction(ticket, ofItsOwn, ofItsOwn && changeable, false, onSignedOut)
  const [chosen, setChosen] = useState('')
  const card = useRef<HTMLElement>(null)
  const summary = useRef<HTMLElement>(null)
  if (!action.drawn) return null

  function link(event: FormEvent) {
    event.preventDefault()
    if (!chosen) return
    const pressed = pressedIn(event)
    void action.run(() => linkTicketService(ticket.number, chosen)).then(async (ok) => {
      if (ok) setChosen('')
      await onChanged(pressed, summary.current, card.current)
    })
  }

  function unlink(serviceId: string, pressed: HTMLElement) {
    void action.run(() => unlinkTicketService(ticket.number, serviceId)).then(() => onChanged(pressed, card.current))
  }

  return (
    <Card title={t('links.services')} ref={card}>
      {ticket.services.length === 0 && <p className="empty">{t('links.noServices')}</p>}
      {ticket.services.length > 0 && (
        <ul className="items wraps">
          {ticket.services.map((s) => (
            <li key={s.id}>
              {s.name}
              {changeable && (
                <button type="button" className="link danger" disabled={action.busy}
                  aria-label={t('links.unlinkNamed', { name: s.name })} onClick={(e) => unlink(s.id, e.currentTarget)}>
                  {t('action.unlink')}
                </button>
              )}
            </li>
          ))}
        </ul>
      )}
      {changeable && (
        <details className="link-more">
          <summary ref={summary}>{t('links.linkService')}</summary>
          <form className="inline-form" onSubmit={link}>
            <label>
              {t('links.addService', { customer: ticket.customer.name })}
              <select value={chosen} disabled={left.length === 0} onChange={(e) => setChosen(e.target.value)}>
                <option value="">
                  {!used.data ? t('links.loading') : left.length === 0 ? t('links.noServiceLeft') : t('service.choose')}
                </option>
                {left.map((s) => <option key={s.id} value={s.id}>{s.name}</option>)}
              </select>
            </label>
            <button type="submit" disabled={action.busy || !chosen}>{t('action.link')}</button>
          </form>
        </details>
      )}
      <Problem error={used.error ?? action.error} />
    </Card>
  )
}

/**
 * How the ticket relates to others. Any ticket without children can have a parent, the help desk's
 * own included (its colleagues can be hit by the same failure); a parent cannot become a child.
 */
export function TicketFamily(props: Props) {
  return (
    <>
      <Parent {...props} />
      <Children {...props} />
      <Announcements {...props} />
    </>
  )
}

function Parent({ ticket, onChanged, onSignedOut }: Props) {
  const { t } = useI18n()
  const session = useSession()
  const actions = contextActions(ticket, session)
  const action = useCardAction(
    ticket, contextCards(ticket, session).parent, actions.attach || actions.detach, false, onSignedOut)
  const [number, setNumber] = useState('')
  const [invalid, setInvalid] = useState(false)
  const card = useRef<HTMLElement>(null)
  const id = useId()
  const parent = ticket.parent
  if (!action.drawn) return null

  function attach(event: FormEvent) {
    event.preventDefault()
    const n = Number(number)
    if (!Number.isInteger(n) || n < 1) {
      setInvalid(true)
      return
    }
    setInvalid(false)
    const pressed = pressedIn(event)
    void action.run(() => setParent(ticket.number, n)).then(async (ok) => {
      if (ok) setNumber('')
      await onChanged(pressed, card.current)
    })
  }

  function detach(pressed: HTMLElement) {
    void action.run(() => clearParent(ticket.number)).then(() => onChanged(pressed, card.current))
  }

  return (
    <Card title={t('parent.title')} ref={card}>
      {parent && (
        <div className="related-tickets">
          <RelatedTicket ticket={parent}>
            {actions.detach && (
              <button type="button" className="link danger" disabled={action.busy} onClick={(e) => detach(e.currentTarget)}>
                {t('parent.detach')}
              </button>
            )}
          </RelatedTicket>
        </div>
      )}
      {actions.attach && (
        <details className="link-more">
          <summary>{t('parent.attachOpen')}</summary>
          <form className="inline-form" onSubmit={attach}>
            <label>
              {t('parent.number')}
              <input type="number" min={1} step={1} inputMode="numeric" required value={number}
                aria-describedby={`${id}-hint`} onChange={(e) => setNumber(e.target.value)} />
            </label>
            <button type="submit" disabled={action.busy || !number}>{t('parent.attach')}</button>
          </form>
          <p className="hint" id={`${id}-hint`}>{t('parent.attachHint')}</p>
        </details>
      )}
      {invalid && actions.attach ? <p className="error" role="alert">{t('inbox.notATicket')}</p> : <Problem error={action.error} />}
    </Card>
  )
}

/**
 * A parent or child ticket, with what can be done with it. A parent of a customer outside the
 * agent's customer access comes by its number and title only, without its state and customer: it is
 * not opened, as it is not found.
 */
function RelatedTicket({ ticket, children }: { ticket: NonNullable<TicketDetail['parent']>; children?: ReactNode }) {
  const { t } = useI18n()
  const called = <><span className="number">#{ticket.number}</span> {ticket.title}</>
  if (ticket.state == null) {
    return (
      <div className="related-ticket outside">
        <span>{called}</span>
        <span className="muted">{t('parent.outsideAccess')}</span>
      </div>
    )
  }
  return (
    <div className="related-ticket">
      <a href={ticketHref(ticket.number)}>{called}</a>
      <TicketStateMark state={ticket.state} />
      <span className="muted">{ticket.customer_name}</span>
      {children}
    </div>
  )
}

function Children({ ticket, onChanged, onSignedOut }: Props) {
  const { t } = useI18n()
  const card = useRef<HTMLElement>(null)
  // Whether the text being written is a message, as the help desk sends mail; null while there is none.
  const [begunWithMail, setBegunWithMail] = useState<boolean | null>(null)
  const session = useSession()
  const { resolvable: pending, howToGetChildren } = contextActions(ticket, session)
  const sending = useSending(ticket, contextCards(ticket, session).children, pending > 0, onSignedOut)
  if (!sending.drawn) return null
  // Without mail nobody is written to: each child takes the text as an internal note. A text goes on as
  // what the agent was told it is, also when that changes meanwhile: the core then refuses it.
  const mail = begunWithMail ?? ticket.can_send_mail

  async function resolve(body: string) {
    const done = await resolveChildren(ticket.number, body, !mail).catch((error) => {
      // The refusal says so, and the form asks for the text again as what it can be now.
      if (error instanceof Refused && error.code === 'mail_not_configured') setBegunWithMail(false)
      if (error instanceof Refused && error.code === 'mail_configured') setBegunWithMail(true)
      throw error
    })
    if (!mail) return `${t('parent.resolved', { count: done.resolved })} ${t('parent.nobodyWrittenTo', { count: done.resolved })}`
    return `${t('parent.resolved', { count: done.resolved })} ${t('parent.writtenTo', { count: done.people_written_to })}`
  }

  return (
    <Card title={t('parent.children')} ref={card}>
      {ticket.children.length > 0 && (
        <ul className="related-tickets">
          {ticket.children.map((c) => <li key={c.number}><RelatedTicket ticket={c} /></li>)}
        </ul>
      )}
      {howToGetChildren && <p className="empty">{t('parent.noChildren')}</p>}
      {/* There while there is nothing to send either: what the last resolve did stays shown after
          the children it resolved have changed state. */}
      <SendForm sending={sending} available={pending > 0} button={t('parent.resolveChildren')}
        field={t(mail ? 'parent.message' : 'parent.solution')}
        hint={t(mail ? 'parent.resolveHint' : 'parent.resolveHintWithoutMail', { count: pending })}
        confirm={t(mail ? 'parent.confirmResolve' : 'parent.confirmResolveWithoutMail', { count: pending, number: ticket.number })}
        onText={(some) => setBegunWithMail(some ? mail : null)} send={resolve} card={card} onChanged={onChanged} />
    </Card>
  )
}

/**
 * Where an announcement is written. The conversation lists those sent, on the parent and on each
 * child its customer's key requesters received them for.
 */
function Announcements({ ticket, onChanged, onSignedOut }: Props) {
  const { t } = useI18n()
  const card = useRef<HTMLElement>(null)
  const announcing = contextCards(ticket, useSession()).announcements
  const sending = useSending(ticket, announcing, announcing, onSignedOut)
  if (!sending.drawn) return null

  async function sendAnnouncement(body: string) {
    const announcement = await announce(ticket.number, body)
    return t('parent.announced', { count: announcement.recipients.length })
  }

  return (
    <Card title={t('parent.announcements')} ref={card}>
      <SendForm sending={sending} available={announcing} button={t('parent.announce')} field={t('parent.announcement')}
        hint={t('parent.announceHint')} confirm={t('parent.confirmAnnounce', { number: ticket.number })}
        send={sendAnnouncement} card={card} onChanged={onChanged} />
    </Card>
  )
}

/** What a card says of the message last sent from it: what was done, or why it was refused. */
function useSending(ticket: TicketDetail, ofItsOwn: boolean, offered: boolean, onSignedOut: () => void) {
  const [done, setDone] = useState<string | null>(null)
  return { ...useCardAction(ticket, ofItsOwn, offered, done !== null, onSignedOut), done, setDone }
}

interface SendFormProps {
  sending: ReturnType<typeof useSending>
  /** Whether there is something to send now; what was done, or went wrong, stays shown anyway. */
  available: boolean
  /** What the button that opens the form, and sends it, says. */
  button: string
  /** The label of the message's field. */
  field: string
  hint: string
  /** The question asked before sending. */
  confirm: string
  /** Told whether there is a text, as it changes. */
  onText?: (some: boolean) => void
  /** Sends the message; returns what to say once it is sent. */
  send: (body: string) => Promise<string>
  /** The card the form is in, which takes the keyboard when the form and its button are gone. */
  card: RefObject<HTMLElement | null>
  onChanged: OnChanged
}

/**
 * A message written from a parent ticket to the people its failure affects: a button opens the
 * form, and sending asks first. What was done stays shown until the form is opened again.
 */
function SendForm({ sending, available, button, field, hint, confirm, onText, send, card, onChanged }: SendFormProps) {
  const { t } = useI18n()
  const { done, setDone } = sending
  const [open, setOpen] = useState(false)
  const [body, setBody] = useState('')
  const opener = useRef<HTMLButtonElement>(null)
  const area = useRef<HTMLTextAreaElement>(null)
  const id = useId()

  function openForm() {
    flushSync(() => {
      setOpen(true)
      setDone(null)
    })
    area.current?.focus()
  }

  function cancel() {
    flushSync(() => setOpen(false))
    sending.clear()
    opener.current?.focus()
  }

  function submit(event: FormEvent) {
    event.preventDefault()
    if (!body.trim()) return
    if (!window.confirm(confirm)) return
    const pressed = pressedIn(event)
    let said: string | null = null
    void sending.run(async () => {
      said = await send(body)
    }).then(async (ok) => {
      if (ok) {
        flushSync(() => {
          setDone(said)
          setBody('')
          onText?.(false)
          setOpen(false)
        })
      }
      await onChanged(pressed, opener.current, card.current)
    })
  }

  return (
    <>
      {done !== null && <p className="done" role="status">{done}</p>}
      {available && !open && (
        <div>
          <button type="button" ref={opener} onClick={openForm}>{button}</button>
        </div>
      )}
      {available && open && (
        <form className="send-form" onSubmit={submit}>
          <label htmlFor={`${id}-body`}>{field}</label>
          <textarea ref={area} id={`${id}-body`} rows={4} value={body} aria-describedby={`${id}-hint`}
            onChange={(e) => {
              setBody(e.target.value)
              onText?.(e.target.value.trim() !== '')
            }} />
          <p className="hint" id={`${id}-hint`}>{hint}</p>
          <div className="move-foot">
            <button type="button" onClick={cancel}>{t('action.cancel')}</button>
            <button type="submit" disabled={sending.busy || !body.trim()}>{button}</button>
          </div>
        </form>
      )}
      <Problem error={sending.error} />
    </>
  )
}
