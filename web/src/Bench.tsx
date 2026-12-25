// The bench: the Tickets section. The queue on the left, in its groups, and the open ticket beside
// it, so that an agent answers one ticket after another without leaving the page (.bench in
// index.css). The ticket and what it is about are the ticket view as it was, moved here whole.
import { useCallback, useEffect, useId, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore } from 'react'
import { Refused, type TicketState, type TicketSummary } from './api/client'
import { addonName } from './addon'
import { Avatar } from './Avatar'
import { filtersInForce, groupRows, isLongWait, waitWords, whenWords, type Group } from './queue'
import { DepartedMarker } from './DepartedMarker'
import { useI18n } from './i18n/context'
import { NewTicket } from './NewTicket'
import { PageHeadSlot } from './pageHeadSlot'
import { ticketHref, type TicketFilters } from './route'
import { Segmented } from './Segmented'
import { useSession } from './session'
import { Tag } from './Tag'
import { TicketFilterBar } from './Tickets'
import { TicketView } from './TicketView'
import { useNow } from './useNow'
import { useQueue } from './useQueue'

/** The window is too narrow for the queue and the ticket side by side (index.css). */
const narrowWindow = '(width < 900px)'

function onNarrowChange(onChange: () => void) {
  const media = window.matchMedia(narrowWindow)
  media.addEventListener('change', onChange)
  return () => media.removeEventListener('change', onChange)
}

/** Whether one column shows at a time. */
function useNarrow(): boolean {
  return useSyncExternalStore(onNarrowChange, () => window.matchMedia(narrowWindow).matches)
}

interface Props {
  /** What the queue is narrowed to. */
  filters: TicketFilters
  /** The ticket the address asks for; null on the address of the list. */
  number: number | null
  /** The address of the list with these filters: the way back from the ticket in a narrow window. */
  listHref: string
  onFilters: (filters: TicketFilters) => void
  /** A ticket changed: what else shows tickets reads them again. */
  onChanged: () => void
  onSignedOut: () => void
}

export function Bench({ filters, number, listHref, onFilters, onChanged, onSignedOut }: Props) {
  const { t } = useI18n()
  // Opening tickets by hand is a permission of its own; reading the queue is not.
  const canOpen = useSession().can('tickets.open')
  const queue = useQueue(filters, onSignedOut)
  const { readings, refresh } = queue
  // Every wait on the queue is counted from the same instant, a minute at a time.
  const now = useNow(true)
  const groups = useMemo(() => groupRows(readings ?? {}, filters.states, now), [readings, filters.states, now])
  const narrow = useNarrow()
  const [opening, setOpening] = useState(false)
  const [filtersShown, setFiltersShown] = useState(false)
  const inForce = filtersInForce(filters)

  // The address of the list opens the first row of the first group: chosen once for the list as
  // the address asks for it, when the queue answers, and kept whatever the queue reads since, so
  // that a refresh never moves the open ticket. Until the queue answers, the ticket open before
  // stays. A ticket's own address says which ticket; coming back from it to the list chooses anew.
  const [last, setLast] = useState<number | null>(number)
  const [chosenFor, setChosenFor] = useState<string | null>(null)
  const first = readings ? groups.find((group) => group.rows.length > 0)?.rows[0].number ?? null : null
  if (number !== null) {
    if (last !== number) {
      setLast(number)
      // The form of a new ticket goes to the ticket it opened: it has done its work.
      setOpening(false)
    }
    if (chosenFor !== null) setChosenFor(null)
  } else if (readings !== null && chosenFor !== listHref) {
    if (last !== first) setLast(first)
    // An empty queue chooses nothing: the first ticket to come is the one to open.
    if (first !== null) setChosenFor(listHref)
  }
  // A ticket the address newly asks for may be one just opened, which the queue has not read yet:
  // it is read again then. The bench's first reading is the queue's own.
  const asked = useRef(number)
  useEffect(() => {
    if (number !== null && number !== asked.current) refresh()
    asked.current = number
  }, [number, refresh])
  // In a narrow window the address of the list shows the queue alone.
  const open = number ?? (narrow ? null : last)

  const changed = useCallback(() => {
    refresh()
    onChanged()
  }, [refresh, onChanged])
  // Held in state, not a ref: the ticket draws its head once the element is on the page.
  const [headSlot, setHeadSlot] = useState<HTMLElement | null>(null)
  const empty = readings !== null && groups.every((group) => group.rows.length === 0)

  return (
    <div className={`bench ${number === null ? 'on-queue' : 'on-ticket'}`}>
      <section className="bench-queue" aria-label={t('bench.queue')}>
        {/* The ticket's title is the page's heading; without a ticket, the section's name is. */}
        {open === null && <h1 className="visually-hidden">{t('desk.tickets')}</h1>}
        <div className="bench-tools">
          <Segmented label={t('bench.whose')} value={filters.assignee}
            segments={[
              { value: 'me', label: t('bench.mine') },
              { value: 'none', label: t('bench.unassigned') },
              { value: '', label: t('bench.everyones') },
            ]}
            onChange={(assignee) => onFilters({ ...filters, assignee })} />
          {canOpen && !opening && (
            <button type="button" className="new-ticket" onClick={() => setOpening(true)}>{t('tickets.new')}</button>
          )}
        </div>
        {/* Open while a filter is in force, so that what narrows the queue is always in sight. */}
        <details className="bench-filters" open={filtersShown || inForce}
          onToggle={(e) => setFiltersShown(e.currentTarget.open)}>
          <summary>{t('bench.filters')}</summary>
          <TicketFilterBar filters={filters} onChange={onFilters} onSignedOut={onSignedOut} />
        </details>
        {canOpen && opening && (
          // A customer picked in the filter is the likely one for the new ticket.
          <NewTicket customerId={filters.customer} onCancel={() => setOpening(false)} onSignedOut={onSignedOut} />
        )}
        {queue.error !== null && (
          <p className="error" role="alert">
            {queue.error instanceof Refused ? queue.error.message : t('error.loadFailed')}
          </p>
        )}
        {readings === null && queue.error === null && <p className="empty">{t('bench.loading')}</p>}
        {empty && <p className="empty">{inForce || filters.assignee ? t('tickets.noMatch') : t('tickets.empty')}</p>}
        {readings !== null && !empty && groups.map((group) => (
          // The agent's own tickets need not say whose they are on every row.
          <QueueGroup key={group.name} group={group} open={open} withAssignee={filters.assignee !== 'me'}
            now={now} readingOn={queue.readingOn} onMore={queue.more} />
        ))}
      </section>
      <div className="bench-ticket">
        {/* What the ticket declares with <PageHead> is drawn here, above its conversation. */}
        <div className="page-head" ref={setHeadSlot} />
        <PageHeadSlot value={headSlot}>
          {open !== null ? (
            <TicketView key={open} number={open} backHref={listHref} onChanged={changed} onSignedOut={onSignedOut} />
          ) : empty && (
            <p className="empty">{t('bench.noTicket')}</p>
          )}
        </PageHeadSlot>
      </div>
    </div>
  )
}

/** A group of the queue: its name, how many rows it has as far as it is read, and the rows. */
function QueueGroup({ group, open, withAssignee, now, readingOn, onMore }: {
  group: Group
  /** The open ticket's number, if any. */
  open: number | null
  withAssignee: boolean
  now: number
  readingOn: TicketState | null
  onMore: (state: TicketState) => void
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
      {group.rows.length === 0 && more === null && <p className="empty">{t('bench.group.none')}</p>}
      {group.rows.length > 0 && (
        <ul>
          {group.rows.map((row) => (
            <li key={row.id}>
              <QueueRow row={row} open={row.number === open} withAssignee={withAssignee} now={now} />
            </li>
          ))}
        </ul>
      )}
      {more && <More rows={group.rows.length} busy={readingOn === more} onMore={() => onMore(more)} />}
    </section>
  )
}

/**
 * A row of the queue, a link to its ticket: who waits (the requester, or the add-on that opened a
 * ticket without one), for how long, the title, the number and the customer, then only what asks
 * for attention: a High or Urgent priority, an asset with a problem, nobody assigned. With
 * `withAssignee`, as where the queue is of everyone's tickets, a row also names its assignee.
 */
function QueueRow({ row, open, withAssignee, now }: {
  row: TicketSummary
  open: boolean
  withAssignee: boolean
  now: number
}) {
  const { t, locale, formatTime } = useI18n()
  const who = row.requester_name?.trim() || row.requester_email
    || (row.opened_by_addon ? addonName(row.opened_by_addon, row.opened_by_addon_display_name) : null)
  const waits = row.state === 'open' || row.state === 'waiting'
  return (
    <a className="bench-row" href={ticketHref(row.number)} aria-current={open ? 'true' : undefined}>
      <Avatar name={who ?? ''} />
      <span className="bench-row-who">
        {who ?? t('bench.row.noRequester')}
        {row.requester_departed && <DepartedMarker />}
      </span>
      {/* The colour only repeats what the words say: how long. */}
      <time className={row.state === 'open' && isLongWait(row.turn_since, now) ? 'bench-row-wait long' : 'bench-row-wait'}
        dateTime={row.turn_since} title={formatTime(row.turn_since)}>
        {waits
          ? t('bench.row.for', { wait: waitWords(row.turn_since, now, t) })
          : t(row.state === 'resolved' ? 'bench.row.resolved' : 'bench.row.closed',
            { when: whenWords(row.turn_since, now, locale, t) })}
      </time>
      <span className="bench-row-title">{row.title}</span>
      <span className="bench-row-about">#{row.number}, {row.customer_name}</span>
      <span className="bench-row-tags">
        {row.priority === 'high' && <Tag tone="warn">{t('priority.high')}</Tag>}
        {row.priority === 'urgent' && <Tag tone="danger">{t('priority.urgent')}</Tag>}
        {row.asset_problem && <Tag tone="danger">{t('bench.row.assetProblem')}</Tag>}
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

/**
 * The end of a group that has more rows than are read: a button that reads a page more, pressed by
 * itself when it comes into view, as when the agent scrolls to the group's end. It is watched anew
 * after every page, so that an end still in view asks again.
 */
function More({ rows, busy, onMore }: { rows: number; busy: boolean; onMore: () => void }) {
  const { t } = useI18n()
  const button = useRef<HTMLButtonElement>(null)
  const latest = useRef(onMore)
  useLayoutEffect(() => {
    latest.current = onMore
  })
  useEffect(() => {
    if (!button.current || !('IntersectionObserver' in window)) return
    const observer = new IntersectionObserver((entries) => {
      if (entries.some((entry) => entry.isIntersecting)) latest.current()
    })
    observer.observe(button.current)
    return () => observer.disconnect()
  }, [rows])
  return (
    <button type="button" className="quiet bench-more" ref={button} disabled={busy} onClick={onMore}>
      {busy ? t('bench.loading') : t('bench.more')}
    </button>
  )
}
