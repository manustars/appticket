// The bench: the Tickets section. The queue on the left, in its groups, and the open ticket beside
// it, so that an agent answers one ticket after another without leaving the page (.bench in
// index.css).
import { useCallback, useEffect, useId, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent } from 'react'
import { countMyOpenTickets, countTicketsAtRisk, Refused, type AtRiskCount, type InboxCount, type OwnRefresh, type TicketState, type TicketSummary } from './api/client'
import { addonName } from './addon'
import { Avatar } from './Avatar'
import { CountBox } from './CountBox'
import {
  chooseOpen, emptyGroupWords, emptyWords, filtersInForce, groupRows, isLongWait, placeOf, rowWhen, step, switchChoices,
  type FilterInForce, type FilterName, type Group, type OpenTicket, type Place,
} from './queue'
import { atRiskLines, rowDeadline } from './deadlineWords'
import { DepartedMarker } from './DepartedMarker'
import { useI18n } from './i18n/context'
import { inboxLimitLines, inboxStanding } from './inboxLimitWords'
import { useNarrow } from './narrow'
import { NewTicketPanel, type JustOpened } from './NewTicket'
import { queueShowing } from './newTicketRules'
import { PageHeadSlot } from './pageHeadSlot'
import { PriorityTag } from './PriorityTag'
import { defaultFilters, go, inboxHref, ticketHref, ticketName, useHash, type TicketFilters } from './route'
import { Segmented } from './Segmented'
import { useSession } from './session'
import { StandingIcon, StandingTag } from './StandingTag'
import { Tag } from './Tag'
import { TicketFilterBar } from './Tickets'
import { TicketView } from './TicketView'
import { useToast } from './toastContext'
import { useLoad } from './useAction'
import { useDeadlineNow } from './useDeadlineNow'
import { useFilterChoices, type FilterChoices } from './useFilterChoices'
import { useMovingRows } from './useMovingRows'
import { useNow } from './useNow'
import { usePoll } from './usePoll'
import { useQueue } from './useQueue'
import { keysAreFree, useShortcuts } from './useShortcuts'
import { lastEnded, type Made, type Undoing } from './useUndo'
import { waitingWords } from './waitingWords'

interface Props {
  /** What the queue is narrowed to. */
  filters: TicketFilters
  /** The ticket the address asks for, or the one that was open as the panel of a new ticket came over it; null on the address of the list. */
  number: number | null
  /** The address of the list with these filters: the way back from the ticket in a narrow window. */
  listHref: string
  /** How many messages wait in the inbox, near its time limit and past it, as the bar says it; null while not known. */
  inbox: InboxCount | null
  /** What the panel of a new ticket starts from, on its address; null while it is closed. */
  newTicket: { asset: string; customer: string } | null
  onNewTicket: () => void
  onCloseNewTicket: () => void
  onFilters: (filters: TicketFilters) => void
  /** Goes to the ticket at `href`, called `name`, with the keyboard at the start of the page. */
  onOpen: (href: string, name: string) => void
  /** Likewise, in place of the address of the panel of a new ticket. */
  onOpenNew: (href: string, name: string) => void
  /** Shows the list of the keyboard shortcuts. */
  onShortcuts: () => void
  /** The undoings under way, and the last one of each ticket. */
  undoings: readonly Undoing[]
  /** The state or the assignee of a ticket was changed, which can be undone. */
  onUndoable: (made: Made) => void
  /** A ticket changed: what else shows tickets reads them again. */
  onChanged: () => void
  onSignedOut: () => void
}

export function Bench({ filters, number, listHref, inbox, newTicket, onNewTicket, onCloseNewTicket, onFilters, onOpen, onOpenNew, onShortcuts, undoings, onUndoable, onChanged, onSignedOut }: Props) {
  const { t } = useI18n()
  // Opening tickets by hand is a permission of its own; reading the queue is not.
  const canOpen = useSession().can('tickets.open')
  // Whatever the queue shows, how many tickets wait for the agent themself.
  const mine = useLoad(countMyOpenTickets, onSignedOut)
  // And how many tickets of anyone's are at risk now.
  const atRisk = useLoad(countTicketsAtRisk, onSignedOut)
  const { reload: recountMine } = mine
  const { reload: recountAtRisk } = atRisk
  const recount = useCallback((ownRefresh: OwnRefresh = false) => {
    void recountMine(ownRefresh)
    void recountAtRisk(ownRefresh)
  }, [recountMine, recountAtRisk])
  usePoll(recount)
  const queue = useQueue(filters, onSignedOut)
  const { readings, refresh, put } = queue
  // Every wait on the queue is counted from the same instant, a minute at a time.
  const now = useNow()
  const groups = useMemo(() => groupRows(readings ?? {}, filters.states, now), [readings, filters.states, now])
  const narrow = useNarrow()
  const choices = useFilterChoices(filters, onSignedOut)
  // Closed until the agent opens it: the pills under it say which filters are in force.
  const [filtersOpen, setFiltersOpen] = useState(false)
  const filtersButton = useRef<HTMLButtonElement>(null)
  const newTicketButton = useRef<HTMLButtonElement>(null)
  const toast = useToast()
  const address = useHash()
  const filtersId = useId()
  const closeOnEscape = (e: KeyboardEvent) => {
    if (e.key !== 'Escape' || !filtersOpen || e.nativeEvent.isComposing) return
    // Escape would also empty the search field in some browsers.
    e.preventDefault()
    setFiltersOpen(false)
    filtersButton.current?.focus()
  }

  // Which ticket is open beside the queue (chooseOpen in queue.ts): the address's, or the first row
  // of the first group, chosen once when the queue answers.
  const [choice, setChoice] = useState<OpenTicket>({ ticket: number, chosenFor: null })
  const first = readings ? groups.find((group) => group.rows.length > 0)?.rows[0].number ?? null : undefined
  const chosen = chooseOpen(choice, number, listHref, first)
  if (chosen !== choice) setChoice(chosen)
  // In a narrow window the address of the list shows the queue alone. The ticket chosen for it is
  // not drawn at all there, rather than drawn and hidden: the page keeps one h1, the section's, and
  // nothing is read from the core for a ticket nobody sees. What was typed in its composer is saved
  // as a draft when it goes, and comes back with it.
  const open = number ?? (narrow ? null : chosen.ticket)

  const changed = useCallback(() => {
    refresh()
    recount()
    onChanged()
  }, [refresh, recount, onChanged])
  // The queue lists the ticket just opened, whatever it was narrowed to. It waits the least, so its row
  // is the last of its group: the group is read on until the row is there, which is then shown.
  const justOpened = useRef<{ number: number; error: unknown } | null>(null)
  const openedTicket = (ticket: JustOpened) => {
    justOpened.current = { number: ticket.number, error: queue.error }
    const showing = queueShowing(filters, ticket, choices.topics)
    if (showing !== filters) {
      onFilters(showing)
      toast({ message: t('newTicket.filtersDropped', { number: ticket.number }) })
    }
    changed()
    onOpenNew(ticketHref(ticket.number), ticketName(ticket.number, ticket.title))
  }
  // An undoing changed a ticket, which need not be the open one.
  const undone = lastEnded(undoings)
  const readFor = useRef(undone)
  useEffect(() => {
    if (undone === 0 || readFor.current === undone) return
    readFor.current = undone
    refresh()
    recount()
  }, [undone, refresh, recount])
  // Held in state, not a ref: the ticket draws its head once the element is on the page.
  const [headSlot, setHeadSlot] = useState<HTMLElement | null>(null)
  const openRow = groups.flatMap((group) => group.rows).find((row) => row.number === open) ?? null
  const queueBox = useRef<HTMLElement>(null)
  const { drawn, ...rowFocus } = useMovingRows(groups, queueBox)

  // J and K: the next row and the one before, from the place the open ticket has in this list.
  const place = useRef<{ listHref: string; is: Place | null }>({ listHref, is: null })
  useLayoutEffect(() => {
    const held = place.current.listHref === listHref ? place.current.is : null
    place.current = { listHref, is: placeOf(groups, open, held) }
  }, [groups, open, listHref])
  // The ticket that J was pressed on at the end of what is read of its group: the next one opens
  // once it is read, unless something else happens first.
  const goesOn = useRef<{ from: number | null; error: unknown } | null>(null)
  const move = (by: 1 | -1) => {
    const to = step(groups, open, place.current.is, by)
    goesOn.current = null
    if (to === null) return
    if ('read' in to) {
      goesOn.current = { from: open, error: queue.error }
      queue.more(to.read)
      return
    }
    const { number: next, title } = to.open
    // Where the queue does not show there is no row to give the keyboard to.
    if (narrow) return onOpen(ticketHref(next), ticketName(next, title))
    const row = queueBox.current?.querySelector<HTMLElement>(`[data-ticket="${next}"]`)
    row?.focus({ preventScroll: true })
    row?.scrollIntoView({ block: 'nearest' })
    go(ticketHref(next))
  }
  useShortcuts({ j: () => move(1), k: () => move(-1) })
  const latestMove = useRef(move)
  useLayoutEffect(() => {
    latestMove.current = move
  })
  useEffect(() => {
    const waiting = goesOn.current
    if (!waiting) return
    const failed = queue.error !== null && queue.error !== waiting.error
    const to = step(groups, open, place.current.is, 1)
    if (waiting.from === open && !failed && to && 'read' in to) return
    goesOn.current = null
    // Not from under somebody who writes by now.
    if (waiting.from === open && !failed && keysAreFree()) latestMove.current(1)
  }, [groups, open, queue.error])
  const { more: readOn, error: queueError } = queue
  useEffect(() => {
    const opened = justOpened.current
    if (!opened || !readings) return
    const failed = queueError !== null && queueError !== opened.error
    // Until its address comes in place of the panel's, another ticket is open.
    if (newTicket) return
    if (failed || narrow || open !== opened.number) {
      justOpened.current = null
      return
    }
    const row = queueBox.current?.querySelector(`[data-ticket="${opened.number}"]`)
    if (row) {
      row.scrollIntoView({ block: 'nearest' })
      justOpened.current = null
    } else if (readings.open?.next) readOn('open', true)
  }, [readings, open, newTicket, narrow, queueError, readOn])
  const empty = readings !== null && groups.every((group) => group.rows.length === 0)

  // How many rows the queue answered with for these filters, told to screen readers once for each
  // change of them: not again at every refresh, nor when a group is read on.
  const [told, setTold] = useState<{ listHref: string; count: number; more: boolean } | null>(null)
  if (readings === null ? told !== null : told?.listHref !== listHref) {
    setTold(readings && {
      listHref,
      count: groups.reduce((count, group) => count + group.rows.length, 0),
      more: groups.some((group) => group.more !== null),
    })
  }

  return (
    <div className={`bench ${number === null ? 'on-queue' : 'on-ticket'}`}>
      <section className="bench-queue" aria-label={t('bench.queue')} ref={queueBox} {...rowFocus}>
        {/* The ticket's title is the page's heading; without a ticket, the section's name is. */}
        {open === null && <h1 className="visually-hidden">{t('desk.tickets')}</h1>}
        <BenchTop mine={mine.error === null ? mine.data : null} inbox={inbox}
          atRisk={atRisk.data} atRiskKnown={atRisk.error === null} filters={filters} onFilters={onFilters} />
        <div className="bench-tools" onKeyDown={closeOnEscape}>
          <Segmented<string> label={t('bench.whose')} value={filters.assignee}
            segments={switchChoices.map((value) => ({ value, label: t(whoseLabel[value]) }))}
            onChange={(assignee) => onFilters({ ...filters, assignee })} />
          <button type="button" ref={filtersButton} aria-expanded={filtersOpen} aria-controls={filtersId}
            onClick={() => setFiltersOpen(!filtersOpen)}>{t('bench.filters')}</button>
          {canOpen && (
            <button type="button" className="new-ticket" ref={newTicketButton} aria-haspopup="dialog" onClick={onNewTicket}>
              {t('tickets.new')}
            </button>
          )}
        </div>
        {/* In the queue's own flow, and closed by its button or Escape only: closing it on a click
            elsewhere would move a row from under the pointer that presses it. Closed, it is kept
            out of sight, so that words typed a moment before are still searched. */}
        <div className="bench-filters" id={filtersId} hidden={!filtersOpen} onKeyDown={closeOnEscape}>
          <TicketFilterBar filters={filters} choices={choices} onChange={onFilters}
            onReset={() => filtersButton.current?.focus()} />
        </div>
        <FiltersInForce filters={filtersInForce(filters)} choices={choices} onFilters={onFilters}
          onNoneLeft={() => filtersButton.current?.focus()} onKeyDown={closeOnEscape} />
        {(queue.error !== null || mine.error !== null || atRisk.error !== null) && (
          <p className="error" role="alert">
            {queue.error instanceof Refused ? queue.error.message : t('error.loadFailed')}
          </p>
        )}
        {readings === null && queue.error === null && <p className="empty">{t('bench.loading')}</p>}
        {empty && <p className="empty">{emptyWords(filters, t)}</p>}
        <p className="visually-hidden" role="status">
          {told && t(told.more ? 'bench.shownOrMore' : 'bench.shown', { count: told.count })}
        </p>
        {readings !== null && !empty && drawn.map((group) => (
          // The agent's own tickets need not say whose they are on every row.
          <QueueGroup key={group.name} group={group} filters={filters} open={open} withAssignee={filters.assignee !== 'me'}
            now={now} readingOn={queue.readingOn} onMore={queue.more} />
        ))}
        <p className="bench-keys">
          <span><kbd>{t('key.j')}</kbd> <kbd>{t('key.k')}</kbd> {t('bench.keys.move')}</span>
          <span><kbd>{t('key.r')}</kbd> {t('bench.keys.reply')}</span>
          <span><kbd>{t('key.n')}</kbd> {t('bench.keys.note')}</span>
          <button type="button" className="quiet" aria-haspopup="dialog" aria-keyshortcuts="?" onClick={onShortcuts}>
            <kbd aria-hidden="true">{t('key.question')}</kbd> {t('bench.keys.all')}
          </button>
        </p>
      </section>
      <div className="bench-ticket">
        {/* What the ticket declares with <PageHead> is drawn here, above its conversation. */}
        <div className="page-head" ref={setHeadSlot} />
        <PageHeadSlot value={headSlot}>
          {open !== null ? (
            <TicketView key={open} number={open} backHref={listHref} now={now} row={openRow} onRead={put}
              undoings={undoings} onUndoable={onUndoable} onChanged={changed} onSignedOut={onSignedOut} />
          ) : empty && (
            <p className="empty">{t('bench.noTicket')}</p>
          )}
        </PageHeadSlot>
      </div>
      {newTicket && (
        // Anew at another address of its own, to which the agent agreed to lose what was typed.
        <NewTicketPanel key={address} asset={newTicket.asset} customer={newTicket.customer}
          fallback={canOpen ? newTicketButton : filtersButton} onClose={onCloseNewTicket} onOpened={openedTicket}
          onSignedOut={onSignedOut} />
      )}
    </div>
  )
}

/** The words of each position of the switch. */
const whoseLabel = { me: 'bench.mine', none: 'bench.unassigned', '': 'bench.everyones' } as const

/**
 * The top of the queue: the line that greets the agent and says how many Open tickets are assigned
 * to them, the box that counts them, the one that counts the tickets at risk now and narrows the
 * queue to them, and, for who sorts the inbox, the one that counts the messages waiting there and
 * leads to it. A count is null while it is not known: the agent's own also after a failure to read
 * it again, as `atRiskKnown` says of the tickets at risk, where the inbox's keeps its last number, as
 * the bar's does. The last two boxes say in words how many are past their time or near it.
 *
 * The tickets at risk are counted among all those the agent has access to, so pressing their box asks
 * for exactly those: the filters in force before give way, and so does whose tickets the switch
 * shows. Pressed again, it removes that filter alone, as the filter's pill does. Without an SLA there
 * is no such box, nor before the core says that there is one.
 */
function BenchTop({ mine, inbox, atRisk, atRiskKnown, filters, onFilters }: {
  mine: number | null
  inbox: InboxCount | null
  /** The last count read, if any; `atRiskKnown` is whether it still holds. */
  atRisk: AtRiskCount | null
  atRiskKnown: boolean
  filters: TicketFilters
  onFilters: (filters: TicketFilters) => void
}) {
  const { t, formatNumber } = useI18n()
  const { agent, can } = useSession()
  const box = (count: number | null) => ({
    value: count === null ? '…' : formatNumber(count), tone: 'warn' as const, empty: !count,
  })
  const standings = (lines: { standing: 'near' | 'past'; words: string }[]) => lines.length > 0
    && lines.map(({ standing, words }) => (
      <span key={standing} className="standing"><StandingIcon standing={standing} />{words}</span>
    ))
  return (
    <>
      <p className="bench-hello">
        {t('bench.hello', { name: agent.name })}
        {mine !== null && ' '}
        {mine !== null && (mine === 0 ? t('bench.noneOpen') : t('bench.yourOpen', { count: mine }))}
      </p>
      <div className="count-boxes">
        <CountBox label={t('bench.box.mine')} {...box(mine)} />
        {typeof atRisk?.tickets === 'number' && (
          <CountBox label={t('bench.box.atRisk')} {...box(atRiskKnown ? atRisk.tickets : null)}
            tone={atRisk.missed > 0 ? 'danger' : 'warn'}
            line={atRiskKnown && standings(atRiskLines(atRisk, t))} pressed={filters.atRisk}
            onPress={() => onFilters(filters.atRisk ? { ...filters, atRisk: false } : { ...defaultFilters, atRisk: true })} />
        )}
        {can('inbox.triage') && (
          <CountBox label={t('bench.box.inbox')} {...box(inbox?.waiting ?? null)} href={inboxHref}
            tone={inbox && inboxStanding(inbox) === 'past' ? 'danger' : 'warn'}
            line={inbox && standings(inboxLimitLines(inbox, t))} />
        )}
      </div>
    </>
  )
}

/**
 * The filters in force, each a pill whose cross removes it. The focus then goes to the cross that
 * takes its place, or to the last one; with none left, `onNoneLeft` says so.
 */
function FiltersInForce({ filters, choices, onFilters, onNoneLeft, onKeyDown }: {
  filters: FilterInForce[]
  choices: FilterChoices
  onFilters: (filters: TicketFilters) => void
  onNoneLeft: () => void
  /** A key pressed on a cross. */
  onKeyDown: (e: KeyboardEvent) => void
}) {
  const { t } = useI18n()
  const list = useRef<HTMLUListElement>(null)
  /** The filter whose cross was pressed, and its place, until it is gone. */
  const removed = useRef<{ name: FilterName; place: number } | null>(null)
  useEffect(() => {
    if (!removed.current || filters.some(({ name }) => name === removed.current?.name)) return
    const { place } = removed.current
    removed.current = null
    const crosses = list.current?.querySelectorAll('button')
    if (crosses?.length) crosses[Math.min(place, crosses.length - 1)].focus()
    else onNoneLeft()
  }, [filters, onNoneLeft])

  if (filters.length === 0) return null
  return (
    <ul className="chips cross-pills" aria-label={t('bench.inForce')} ref={list} onKeyDown={onKeyDown}>
      {filters.map(({ name, without }, place) => {
        const filter = t('bench.inForce.filter', { filter: t(filterLabel[name]), value: choices.valueOf(name) })
        const remove = t('bench.inForce.remove', { filter })
        return (
          <li key={name}>
            {filter}
            <button type="button" aria-label={remove} title={remove}
              onClick={() => { removed.current = { name, place }; onFilters(without) }}>
              <span aria-hidden="true">×</span>
            </button>
          </li>
        )
      })}
    </ul>
  )
}

/** The name of each filter, as the filter bar has it. */
const filterLabel = {
  states: 'filters.state', atRisk: 'filters.deadline', assignee: 'filters.assignee', asset: 'filters.asset', customer: 'filters.customer',
  site: 'filters.site', topic: 'filters.topic', q: 'filters.search',
} as const

/** A group of the queue: its name, how many rows it has as far as it is read, and the rows. */
function QueueGroup({ group, filters, open, withAssignee, now, readingOn, onMore }: {
  group: Group
  filters: TicketFilters
  /** The open ticket's number, if any. */
  open: number | null
  withAssignee: boolean
  now: number
  readingOn: TicketState | null
  onMore: (state: TicketState, byItself?: boolean) => void
}) {
  const { t, formatNumber } = useI18n()
  const id = useId()
  const { more } = group
  return (
    <section className="bench-group" aria-labelledby={id}>
      <h2 id={id}>
        {t(`bench.group.${group.name}`)}{' '}
        <span className="count">
          {more ? t('bench.group.orMore', { count: group.rows.length }) : formatNumber(group.rows.length)}
        </span>
      </h2>
      {group.rows.length === 0 && more === null && <p className="empty">{emptyGroupWords(group.name, filters, t)}</p>}
      {group.rows.length > 0 && (
        <ul>
          {group.rows.map((row) => (
            <li key={row.id}>
              <QueueRow row={row} open={row.number === open} withAssignee={withAssignee} now={now} />
            </li>
          ))}
        </ul>
      )}
      {more && <More rows={group.rows.length} busy={readingOn === more} onMore={(byItself) => onMore(more, byItself)} />}
    </section>
  )
}

/**
 * A row of the queue, a link to its ticket: who waits (the requester, or the add-on that opened a
 * ticket without one), for how long, the title, the number and the customer, then only what asks for
 * attention: a High or Urgent priority, an asset with a problem, its nearest deadline, what a waiting
 * ticket waits for, nobody assigned. With `withAssignee`, as where the queue is of everyone's
 * tickets, a row also names its assignee.
 */
function QueueRow({ row, open, withAssignee, now }: {
  row: TicketSummary
  open: boolean
  withAssignee: boolean
  now: number
}) {
  const { t, locale, formatTime } = useI18n()
  const reason = waitingWords(row, { t, locale })
  // The icon says that the solution time is stopped: a ticket without one has the reason alone.
  const stopped = row.deadlines.some((deadline) => deadline.state === 'stopped')
  const who = row.requester_name?.trim() || row.requester_email
    || (row.opened_by_addon ? addonName(row.opened_by_addon, row.opened_by_addon_display_name) : null)
  // Open or waiting: there is work left on the ticket.
  const waits = row.state === 'open' || row.state === 'waiting'
  return (
    <a className="bench-row" href={ticketHref(row.number)} data-ticket={row.number} aria-current={open ? 'true' : undefined}>
      <Avatar name={who ?? ''} />
      <span className="bench-row-who">
        {who ?? t('bench.row.noRequester')}
        {row.requester_departed && <DepartedMarker />}
      </span>
      {/* Since when the ticket's turn is whose it is: in words for how long on an open ticket, where
          the colour only repeats what they say, and as a day on the others. The exact time is under
          the pointer only: the row is a link, which can hold no button to press for it as the
          lists' instants have, so the keyboard does not reach it here. The band
          of the open ticket has it in their reach (TicketHead.tsx). */}
      <time className={isLongWait(row, now) ? 'bench-row-wait long' : 'bench-row-wait'}
        dateTime={row.turn_since} title={formatTime(row.turn_since)}>
        {rowWhen(row, now, locale, t)}
      </time>
      <span className="bench-row-title">{row.title}</span>
      <span className="bench-row-about">#{row.number}, {row.customer_name}</span>
      <span className="bench-row-tags">
        {(row.priority === 'high' || row.priority === 'urgent') && <PriorityTag priority={row.priority} />}
        {row.asset_problem && <Tag tone="danger">{t('bench.row.assetProblem')}</Tag>}
        <DeadlineTag row={row} now={now} />
        {reason !== null && (stopped ? <StandingTag standing="stopped">{reason}</StandingTag> : <Tag>{reason}</Tag>)}
        {/* Nobody assigned asks for attention while there is work left on the ticket. */}
        {waits && !row.assignee_name && <Tag>{t('bench.row.unassigned')}</Tag>}
        {withAssignee && row.assignee_name && (
          <span className="bench-row-assignee">
            <span className="visually-hidden">{t('tickets.assignee')}: </span>{row.assignee_name}
          </span>
        )}
      </span>
    </a>
  )
}

/** The ticket's nearest deadline on its row; nothing without one. That it is at risk is read aloud too. */
function DeadlineTag({ row, now }: { row: TicketSummary; now: number }) {
  const i18n = useI18n()
  const deadline = rowDeadline(row, useDeadlineNow(row, now), i18n)
  if (!deadline) return null
  return (
    <StandingTag standing={deadline.standing}>
      {deadline.standing === 'near' && <span className="visually-hidden">{i18n.t('deadline.at_risk')}: </span>}
      {deadline.words}
    </StandingTag>
  )
}

/**
 * The end of a group that has more rows than are read: a button, and the page more is asked as soon
 * as it comes into view, as when the agent scrolls to the group's end. It is watched anew after
 * every page, so that an end still in view asks again. That page is asked `byItself`, and is no
 * activity of the agent's: a refresh can bring the end into view with nobody at the desk. A button
 * that can be pressed is in view, so its page is asked already; a press sends a request of its own
 * only when that reading failed, which left the rows as they were and the end unwatched. While a
 * page is being read the button stays in the keyboard's reach and a press asks nothing more.
 */
function More({ rows, busy, onMore }: { rows: number; busy: boolean; onMore: (byItself: boolean) => void }) {
  const { t } = useI18n()
  const button = useRef<HTMLButtonElement>(null)
  const latest = useRef(onMore)
  useLayoutEffect(() => {
    latest.current = onMore
  })
  useEffect(() => {
    if (!button.current || !('IntersectionObserver' in window)) return
    const observer = new IntersectionObserver((entries) => {
      if (entries.some((entry) => entry.isIntersecting)) latest.current(true)
    })
    observer.observe(button.current)
    return () => observer.disconnect()
  }, [rows])
  return (
    <button type="button" className="quiet bench-more" ref={button} aria-disabled={busy}
      onClick={() => { if (!busy) onMore(false) }}>
      {busy ? t('bench.loading') : t('bench.more')}
    </button>
  )
}
