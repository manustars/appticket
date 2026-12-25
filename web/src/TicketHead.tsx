// The top of the open ticket on the bench: what it is of, the band that says whose turn it is, and
// the compact controls that change it (.turn-band and .ticket-controls in index.css).
import {
  setAssignee,
  setPriority,
  setState,
  setTopic,
  type AgentEntry,
  type Priority,
  type TicketDetail,
  type TicketState,
} from './api/client'
import { CompactSelect } from './CompactSelect'
import { useI18n } from './i18n/context'
import { Instant } from './Instant'
import { isLongWait, turnWords, whenWords } from './queue'
import { customerHref, ticketHref } from './route'
import { useSession } from './session'
import { TicketStateMark } from './StateMark'
import { TopicPath, TopicPicker } from './TopicPicker'

const states: TicketState[] = ['open', 'waiting', 'resolved', 'closed']
const priorities: Priority[] = ['low', 'normal', 'high', 'urgent']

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
      {ticket.sites?.map((site) => (
        <span key={site.id}>{', '}<a href={customerHref(ticket.customer.id, 'sites-and-requesters')}>{site.name}</a></span>
      ))}
    </>
  )
}

/**
 * Whose turn it is on the ticket and since when, in the words and from the instant its row on the
 * queue has, with the exact time within reach of the keyboard, which a row cannot give. `write`
 * says what the agent may write now, as the composer does; null where there is no composer.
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
  return (
    <div className={open && isLongWait(ticket.turn_since, now) ? 'turn-band long' : 'turn-band'}>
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
          <button type="button" disabled={!write.reply} onClick={() => onWrite('reply')}>{t('bench.band.reply')}</button>
          <button type="button" disabled={!write.note} onClick={() => onWrite('note')}>{t('bench.band.note')}</button>
        </div>
      )}
    </div>
  )
}

/**
 * The ticket's state, priority, assignee and topic as compact selects, each showing what the ticket
 * has: a change refused leaves it so. Only what the agent's role allows can be changed, and nothing
 * on a closed ticket.
 */
export function TicketControls({ ticket, agents, busy, onChange, onSignedOut }: {
  ticket: TicketDetail
  /** The agents the ticket can be assigned to: those with access to its customer. */
  agents: AgentEntry[]
  /** While a change is on its way. */
  busy: boolean
  /** Runs a change and reads the ticket again; resolves to whether the core took it. */
  onChange: (change: () => Promise<void>) => Promise<boolean>
  onSignedOut: () => void
}) {
  const { t } = useI18n()
  const { agent, can } = useSession()
  const { number, topic } = ticket
  const canWork = can('tickets.work')
  const closed = ticket.state === 'closed'
  const assigneeId = ticket.assignee?.id ?? null
  /**
   * Whether the agent may make `target` the assignee (null: nobody). Taking the ticket, or giving
   * back one's own, is working on it; anything else is assigning it to others.
   */
  const mayAssign = (target: string | null) => {
    const own = target === null ? assigneeId === null || assigneeId === agent.id : target === agent.id
    return can(own ? 'tickets.work' : 'tickets.assign')
  }
  // The agents the role lets the agent pick, and the current assignee whoever it is.
  const assignable = agents.filter((a) => a.id === assigneeId || mayAssign(a.id))
  const canChangeAssignee = mayAssign(null) || agents.some((a) => a.id !== assigneeId && mayAssign(a.id))

  function changeState(state: TicketState) {
    if (state === 'closed' && !window.confirm(t('ticket.confirmClose', { number }))) return
    void onChange(() => setState(number, state))
  }

  return (
    <div className="ticket-controls" role="group" aria-label={t('ticket.controls')}>
      <CompactSelect label={t('ticket.state')} value={ticket.state} disabled={closed || !canWork} busy={busy}
        onChange={(state) => changeState(state as TicketState)}>
        {states.map((s) => <option key={s} value={s}>{t(`state.${s}`)}</option>)}
      </CompactSelect>
      <CompactSelect label={t('ticket.priority')} value={ticket.priority} disabled={closed || !canWork} busy={busy}
        attention={ticket.priority === 'urgent' ? 'strong' : ticket.priority === 'high' ? 'plain' : undefined}
        onChange={(priority) => void onChange(() => setPriority(number, priority as Priority))}>
        {priorities.map((p) => <option key={p} value={p}>{t(`priority.${p}`)}</option>)}
      </CompactSelect>
      <CompactSelect label={t('ticket.assignee')} value={assigneeId ?? ''} disabled={closed || !canChangeAssignee}
        busy={busy} onChange={(id) => void onChange(() => setAssignee(number, id || null))}>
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
  )
}
