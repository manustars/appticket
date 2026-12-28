// The top of the open ticket on the bench: what it is of, the band that says whose turn it is, its
// deadline, and the compact controls that change it (.turn-band, .ticket-deadline and
// .ticket-controls in index.css).
import { useEffect, useId, useRef, useState, type FormEvent, type KeyboardEvent } from 'react'
import {
  getSlaSettings,
  setPriority,
  setTopic,
  type AgentEntry,
  type Priority,
  type TicketDetail,
  type TicketState,
  type WaitingReason,
} from './api/client'
import { CompactSelect } from './CompactSelect'
import { dayIn } from './dates'
import { ticketDeadline } from './deadlineWords'
import { useI18n } from './i18n/context'
import { Instant } from './Instant'
import { isLongWait, turnWords, whenWords } from './queue'
import { customerHref, ticketHref } from './route'
import { useSession } from './session'
import { StandingIcon } from './StandingTag'
import { TicketStateMark } from './StateMark'
import { mayAssign as mayAssignTo, type Change } from './ticketChanges'
import { TopicPath, TopicPicker } from './TopicPicker'
import { useLoad } from './useAction'
import { useDeadlineNow } from './useDeadlineNow'
import { useShortcuts } from './useShortcuts'
import { waitingWords, type WaitsFor } from './waitingWords'

const states: TicketState[] = ['open', 'waiting', 'resolved', 'closed']
const priorities: Priority[] = ['low', 'normal', 'high', 'urgent']
const waitingReasons: WaitingReason[] = ['customer', 'third_party', 'agreed_intervention']

/**
 * The line above the title: the number, which leads to the ticket's own address also where the
 * list's is shown, the customer, and the sites the ticket is at. A site has no page of its own: its
 * link opens the customer's page where its sites are.
 */
export function TicketAbout({ ticket }: { ticket: TicketDetail }) {
  return (
    <>
      <a href={ticketHref(ticket.number)}>#{ticket.number}</a>
      {', '}<a href={customerHref(ticket.customer.id)}>{ticket.customer.name}</a>
      {ticket.sites.map((site) => (
        <span key={site.id}>{', '}<a href={customerHref(ticket.customer.id, 'sites-and-requesters')}>{site.name}</a></span>
      ))}
    </>
  )
}

/**
 * Whose turn it is on the ticket and since when, in the words and from the instant its row on the
 * queue has, with the exact time within reach of the keyboard, which a row cannot give. `write`
 * says what the agent may write now, as the composer does; null where there is no composer. R and N
 * do what the two buttons do, and nothing while a button cannot be pressed.
 */
export function TurnBand({ ticket, now, write, onWrite }: {
  ticket: TicketDetail
  /** The instant the queue counts its waits from. */
  now: number
  write: { reply: boolean; note: boolean } | null
  /** Opens the composer for a reply or a note. */
  onWrite: (mode: 'reply' | 'note') => void
}) {
  const { t, rich, locale } = useI18n()
  const { key, time } = turnWords(ticket, now, locale, t)
  const open = ticket.state === 'open'
  useShortcuts({
    r: write?.reply ? () => onWrite('reply') : undefined,
    n: write?.note ? () => onWrite('note') : undefined,
  })
  return (
    <div className={isLongWait(ticket, now) ? 'turn-band long' : 'turn-band'}>
      <p>
        <TicketStateMark state={ticket.state} shapeOnly />
        <span>
          {/* An open ticket says for how long it has waited, then from when; the others from when. */}
          <strong>{rich(key, { time: open ? time : <Instant at={ticket.turn_since}>{time}</Instant> })}</strong>
          {open && <> <span className="muted"><Instant at={ticket.turn_since}>{whenWords(ticket.turn_since, now, locale, t)}</Instant></span></>}
        </span>
      </p>
      {write && (
        <div className="turn-actions">
          <button type="button" disabled={!write.reply} aria-keyshortcuts="R" onClick={() => onWrite('reply')}>
            {t('bench.band.reply')}<kbd aria-hidden="true">{t('key.r')}</kbd>
          </button>
          <button type="button" disabled={!write.note} aria-keyshortcuts="N" onClick={() => onWrite('note')}>
            {t('bench.band.note')}<kbd aria-hidden="true">{t('key.n')}</kbd>
          </button>
        </div>
      )}
    </div>
  )
}

/** The ticket's nearest deadline, or why there is none to come, with the time its SLA gives its priority. */
export function DeadlineLine({ ticket, now }: { ticket: TicketDetail; now: number }) {
  const { standing, words, sla } = ticketDeadline(ticket, useDeadlineNow(ticket, now), useI18n())
  return (
    <p className={standing ? `ticket-deadline ${standing}` : 'ticket-deadline'}>
      {standing && <StandingIcon standing={standing} />}
      <span>{standing ? <strong>{words}</strong> : words}{sla && <> <span className="muted">{sla}</span></>}</span>
    </p>
  )
}

/**
 * The ticket's state, priority, assignee and topic as compact selects, each showing what the ticket
 * has: a change refused leaves it so. Waiting, chosen, asks what the ticket waits for before
 * anything changes; a waiting ticket says it beside its state, where a press asks it again. Only what
 * the agent's role allows can be changed, and nothing on a closed ticket.
 */
export function TicketControls({ ticket, now, agents, busy, onChange, onUndoableChange, onSignedOut }: {
  ticket: TicketDetail
  /** The instant that says which day today is. */
  now: number
  /** The agents the ticket can be assigned to: those with access to its customer. */
  agents: AgentEntry[]
  /** While a change is on its way. */
  busy: boolean
  /** Runs a change and reads the ticket again; resolves to whether the core took it. */
  onChange: (change: () => Promise<void>) => Promise<boolean>
  /** The same for a change of state or of assignee, which a toast then names and offers to undo. */
  onUndoableChange: (change: Change) => Promise<boolean>
  onSignedOut: () => void
}) {
  const { t, locale } = useI18n()
  const session = useSession()
  const { number, topic } = ticket
  const canWork = session.can('tickets.work')
  const closed = ticket.state === 'closed'
  const assigneeId = ticket.assignee?.id ?? null
  const mayAssign = (target: string | null) => mayAssignTo(target, assigneeId, session)
  // The agents the role lets the agent pick, and the current assignee whoever it is.
  const assignable = agents.filter((a) => a.id === assigneeId || mayAssign(a.id))
  const canChangeAssignee = mayAssign(null) || agents.some((a) => a.id !== assigneeId && mayAssign(a.id))

  // Whether what the ticket waits for is being asked, to put it in Waiting or to change it: on a
  // ticket that came to wait, or waits no longer, meanwhile, there is nothing left to ask.
  const [asking, setAsking] = useState<'put' | 'change' | null>(null)
  const controls = useRef<HTMLDivElement>(null)
  const reason = useRef<HTMLButtonElement>(null)
  const question = useId()
  const waits = ticket.state === 'waiting'
  if (asking && (closed || !canWork || waits !== (asking === 'change'))) setAsking(null)
  // The question gives the keyboard back, when it goes with it, to what it was opened from: the
  // state, or the reason while the ticket waits.
  const asked = useRef(asking)
  useEffect(() => {
    const before = asked.current
    asked.current = asking
    if (asking || !before || document.activeElement !== document.body) return
    const opener = before === 'change' ? reason.current : null
    ;(opener ?? controls.current?.querySelector('select'))?.focus()
  }, [asking])
  const waitsFor = waitingWords(ticket, { t, locale })

  /** Whether the question can go: the answer was taken, or is what the ticket waits for already. */
  async function answer(waitFor: WaitsFor): Promise<boolean> {
    if (!waits) return onUndoableChange({ state: { state: 'waiting', ...waitFor } })
    return (waitFor.waiting_reason === ticket.waiting_reason && waitFor.agreed_date === (ticket.agreed_date ?? null))
      || onUndoableChange({ state: { state: 'waiting', ...waitFor, only_if_waiting: true } })
  }

  function changeState(state: TicketState) {
    setAsking(state === 'waiting' ? 'put' : null)
    if (state === 'waiting') return
    if (state === 'closed' && !window.confirm(t('ticket.confirmClose', { number }))) return
    void onUndoableChange({ state: { state } })
  }

  return (
    <>
      <div className="ticket-controls" role="group" aria-label={t('ticket.controls')} ref={controls}>
        <CompactSelect label={t('ticket.state')} value={ticket.state} disabled={closed || !canWork} busy={busy}
          onChange={(state) => changeState(state as TicketState)}>
          {states.map((s) => <option key={s} value={s}>{t(`state.${s}`)}</option>)}
        </CompactSelect>
        {waitsFor !== null && (canWork ? (
          <button type="button" className="compact-select fixed reason" ref={reason} aria-disabled={busy || undefined}
            aria-expanded={asking === 'change'} aria-controls={asking === 'change' ? question : undefined}
            onClick={() => { if (!busy) setAsking(asking === 'change' ? null : 'change') }}>
            <span>{t('ticket.waiting.reason')}</span> <strong>{waitsFor}</strong>
          </button>
        ) : (
          <span className="compact-select fixed">
            <span>{t('ticket.waiting.reason')}</span> <strong>{waitsFor}</strong>
          </span>
        ))}
        <CompactSelect label={t('ticket.priority')} value={ticket.priority} disabled={closed || !canWork} busy={busy}
          attention={ticket.priority === 'urgent' ? 'strong' : ticket.priority === 'high' ? 'plain' : undefined}
          onChange={(priority) => void onChange(() => setPriority(number, priority as Priority))}>
          {priorities.map((p) => <option key={p} value={p}>{t(`priority.${p}`)}</option>)}
        </CompactSelect>
        <CompactSelect label={t('ticket.assignee')} value={assigneeId ?? ''} disabled={closed || !canChangeAssignee}
          busy={busy} onChange={(id) => void onUndoableChange({ assignee: agents.find((a) => a.id === id) ?? null })}>
          {(assigneeId === null || mayAssign(null)) && <option value="">{t('ticket.unassigned')}</option>}
          {/* The current assignee stays visible even before the agents list arrives. */}
          {ticket.assignee && !agents.some((a) => a.id === assigneeId) && (
            <option value={ticket.assignee.id}>{ticket.assignee.name}</option>
          )}
          {assignable.map((a) => <option key={a.id} value={a.id}>{a.name}</option>)}
        </CompactSelect>
        {/* Fields to choose it with for an agent who may change it, else its path. */}
        {!closed && canWork ? (
          <TopicPicker compact topic={topic ?? null} busy={busy}
            onChoose={(topicId) => onChange(() => setTopic(number, topicId))} onSignedOut={onSignedOut} />
        ) : (
          <span className="compact-select fixed">
            <span>{t('ticket.topic')}</span>
            <strong>{topic ? <TopicPath topic={topic} /> : t('ticket.noTopic')}</strong>
          </span>
        )}
      </div>
      {asking && (
        <WaitingQuestion key={asking} id={question} now={now} busy={busy} waitsFor={asking === 'change' ? ticket : null}
          onSignedOut={onSignedOut} onCancel={() => setAsking(null)}
          onAnswer={async (waitFor) => { if (await answer(waitFor)) setAsking(null) }} />
      )}
    </>
  )
}

/**
 * Asks what the ticket is to wait for, and the date of an intervention agreed for one, before it is
 * put in Waiting. No reason is chosen beforehand: it is the agent who says it. Of a ticket that waits
 * already, it asks from what it waits for, `waitsFor`. A change refused leaves the question as it was
 * answered.
 *
 * The date field takes no day before today where the help desk is, by its time zone and not the
 * browser's; while that is not known it takes any, and the core refuses a day that is past.
 */
function WaitingQuestion({ id, now, busy, waitsFor, onAnswer, onCancel, onSignedOut }: {
  id: string
  now: number
  busy: boolean
  waitsFor: WaitsFor | null
  /** The date is null for a reason that has none. */
  onAnswer: (waitFor: WaitsFor) => void
  onCancel: () => void
  onSignedOut: () => void
}) {
  const { t } = useI18n()
  const settings = useLoad(getSlaSettings, onSignedOut).data
  const [reason, setReason] = useState<WaitingReason | null>(waitsFor?.waiting_reason ?? null)
  const [date, setDate] = useState(waitsFor?.agreed_date ?? '')
  // The reason chosen as the question opens, else the first.
  const [start] = useState(reason ?? waitingReasons[0])
  const first = useRef<HTMLInputElement>(null)
  useEffect(() => first.current?.focus(), [])

  function submit(event: FormEvent) {
    event.preventDefault()
    if (!busy && reason) onAnswer({ waiting_reason: reason, agreed_date: reason === 'agreed_intervention' ? date : null })
  }
  function leave(event: KeyboardEvent) {
    if (event.key === 'Escape' && !busy) onCancel()
  }

  return (
    <form className="waiting-question" id={id} onSubmit={submit} onKeyDown={leave}>
      <fieldset>
        <legend>{t('ticket.waiting.reason')}</legend>
        {waitingReasons.map((r) => (
          <label key={r}>
            <input type="radio" name={`${id}-reason`} required ref={r === start ? first : undefined}
              checked={reason === r} onChange={() => setReason(r)} />
            {t(`waitingReason.${r}`)}
          </label>
        ))}
      </fieldset>
      {reason === 'agreed_intervention' && (
        <label className="waiting-date">
          {t('ticket.waiting.date')}
          <input type="date" required min={settings ? dayIn(settings.time_zone, now) : undefined} value={date} onChange={(e) => setDate(e.target.value)} />
        </label>
      )}
      {/* Held, not disabled, while the change is on its way, so that the keyboard keeps its place. */}
      <div className="waiting-foot">
        <button type="button" aria-disabled={busy || undefined} onClick={() => { if (!busy) onCancel() }}>
          {t('action.cancel')}
        </button>
        <button type="submit" aria-disabled={busy || undefined}>{t(waitsFor ? 'ticket.waiting.change' : 'ticket.waiting.put')}</button>
      </div>
    </form>
  )
}
