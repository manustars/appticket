import { useCallback, useEffect, useId, useRef, useState, type FormEvent } from 'react'
import { flushSync } from 'react-dom'
import {
  getDraft,
  getTicket,
  getTicketHistory,
  listAssignableAgents,
  listCustomers,
  listCustomerServices,
  moveTicket,
  Unauthorized,
  type AgentEntry,
  type CustomerEntry,
  type DraftMode,
  type Moved,
  type OwnRefresh,
  type Service,
  type TicketChange,
  type TicketDetail,
  type TicketSummary,
} from './api/client'
import { useI18n } from './i18n/context'
import { AssetsOnTicket } from './AssetsOnTicket'
import { Composer, type CaretRequest } from './Composer'
import { composerMode, replyPossible, type MayWrite } from './composerRules'
import { Conversation } from './Conversation'
import { useDraftKeeper } from './drafts'
import { PageHead } from './PageHead'
import { ReplyDrafts, TicketProposals } from './Proposals'
import { FollowedTicket } from './FollowedTicket'
import { originWords } from './origin'
import { RequesterCard } from './RequesterCard'
import { useSession } from './session'
import { TicketAbout, TicketControls, TurnBand } from './TicketHead'
import { TicketFamily, TicketServices } from './TicketLinks'
import { RequesterMoveWarnings, UnlinkWarning } from './MoveWarnings'
import { useMovePreview } from './movePreview'
import { useLoad } from './useAction'
import { usePoll } from './usePoll'

interface Props {
  number: number
  /** Where "back" goes: the ticket list as it was last filtered. */
  backHref: string
  /** The instant the queue counts its waits from, so that the ticket says of its turn what its row does. */
  now: number
  /** The ticket's row on the queue, when it has one. */
  row: TicketSummary | null
  /** Called with the ticket each time it is read, so that its row shows what the ticket does. */
  onRead: (ticket: TicketDetail) => void
  /** Called after a change, so the lists follow it. */
  onChanged: () => void
  onSignedOut: () => void
}

/**
 * Runs a change of what is above the composer; when the keyboard is in the composer and that is in
 * view, the page scrolls by as much as it moved, so that what is being typed stays where it is. Out
 * of view, the agent is reading something else, which stays where it is by itself.
 */
function keepingTyping(change: () => void) {
  const focused = document.activeElement
  const before = focused?.closest('.composer') ? focused.getBoundingClientRect() : null
  flushSync(change)
  if (focused && before && before.bottom > 0 && before.top < window.innerHeight) {
    window.scrollBy(0, focused.getBoundingClientRect().top - before.top)
  }
}

export function TicketView({ number, backHref, now, row, onRead, onChanged, onSignedOut }: Props) {
  const { t, formatTime, errorText } = useI18n()
  const { can, allCustomers } = useSession()
  const canWork = can('tickets.work')
  const [ticket, setTicket] = useState<TicketDetail | null>(null)
  // Failures are kept as they came and put into words when shown, so they follow the language.
  const [loadError, setLoadError] = useState<unknown>(null)
  // The ticket's history, newest first, for the changes its conversation shows. One that cannot be
  // read leaves the ticket as it is: what was read before stays, and the conversation says so.
  const [history, setHistory] = useState<TicketChange[]>([])
  const [historyError, setHistoryError] = useState<unknown>(null)
  // Whether the history is being read, and the reading asked for meanwhile, if any: a slow one is
  // followed by one more, never joined by others.
  const readingHistory = useRef(false)
  const historyAgain = useRef<{ ownRefresh: OwnRefresh } | null>(null)
  // The agents the ticket can be assigned to: those with access to its customer.
  const [agents, setAgents] = useState<AgentEntry[]>([])
  // Customers that can get tickets, for moving the ticket to one of them.
  const [customers, setCustomers] = useState<CustomerEntry[] | null>(null)
  // A failed change of the controls under the title, or a failed read of the agents to assign: shown
  // under them. A failed move, or a failed read of the customers to move to: shown in the details. A
  // failed read of the agent's draft: shown by the composer.
  const [controlError, setControlError] = useState<unknown>(null)
  const [actionError, setActionError] = useState<unknown>(null)
  const [draftError, setDraftError] = useState<unknown>(null)
  const [busy, setBusy] = useState(false)
  const [moving, setMoving] = useState(false)
  // What the last move did: how many tickets it took along, how many links it removed.
  const [moved, setMoved] = useState<Moved | null>(null)
  // Only the latest load may update the view: a slow poll must not overwrite a newer answer.
  const latest = useRef(0)
  // The composer's text and mode live here, so that an accepted draft reply can be put into it.
  const [draft, setDraft] = useState('')
  // null until the agent picks: reply when there is a requester, else note.
  const [chosen, setChosen] = useState<DraftMode | null>(null)
  // The add-on whose accepted draft is in the composer, unsent.
  const [draftFrom, setDraftFrom] = useState<string | null>(null)
  // Asks the composer to put the caret after a text put into it (a restored or accepted draft), and,
  // for an accepted one, to come into view with the focus.
  const [caretAsked, setCaretAsked] = useState<CaretRequest | null>(null)
  const askCaret = useCallback((focus: boolean) => setCaretAsked((last) => ({ seq: (last?.seq ?? 0) + 1, focus })), [])
  // The composer's text is kept on the core as the agent's draft.
  const keeper = useDraftKeeper(number, onSignedOut)
  const { known, changed: keep } = keeper
  // Set once the agent types: a draft loaded after that does not overwrite the text.
  const touched = useRef(false)
  // Set once the agent's draft is read, and the mode the agent picked: one picked before the draft
  // is read stays, and the draft's text goes in it, never lost to an empty one saved over it.
  const draftRead = useRef(false)
  const pickedMode = useRef<DraftMode | null>(null)
  // What says that nothing can be written: the keyboard goes there when a draft's band goes away.
  const notice = useRef<HTMLParagraphElement>(null)
  const context = useRef<HTMLElement>(null)
  const id = useId()

  const fail = useCallback((error: unknown, show: (error: unknown) => void) => {
    if (error instanceof Unauthorized) onSignedOut()
    else show(error)
  }, [onSignedOut])

  // The latest load while it is under way.
  const loading = useRef<Promise<void> | null>(null)

  /** Reads the ticket's history, beside the ticket, which does not wait for it, nor do its controls. */
  const loadHistory = useCallback(async (ownRefresh: OwnRefresh) => {
    historyAgain.current = { ownRefresh }
    if (readingHistory.current) return
    readingHistory.current = true
    while (historyAgain.current) {
      const asked: { ownRefresh: OwnRefresh } = historyAgain.current
      historyAgain.current = null
      try {
        const changes = await getTicketHistory(number, asked.ownRefresh)
        keepingTyping(() => {
          setHistory(changes)
          setHistoryError(null)
        })
      } catch (error) {
        keepingTyping(() => fail(error, setHistoryError))
      }
    }
    readingHistory.current = false
  }, [number, fail])

  /** Reads the ticket; resolves once the latest load has ended, when another began meanwhile. */
  const load = useCallback((ownRefresh: OwnRefresh = false): Promise<void> => {
    const mine = ++latest.current
    void loadHistory(ownRefresh)
    async function read() {
      try {
        const detail = await getTicket(number, ownRefresh)
        if (mine === latest.current) {
          setTicket(detail)
          setLoadError(null)
          onRead(detail)
        }
      } catch (error) {
        if (mine === latest.current) fail(error, setLoadError)
      }
      if (mine === latest.current) loading.current = null
      else if (loading.current) await loading.current
    }
    return (loading.current = read())
  }, [number, fail, onRead, loadHistory])

  useEffect(() => {
    // Opening the ticket is the agent's doing.
    const first = setTimeout(() => void load(), 0)
    return () => clearTimeout(first)
  }, [load])
  // Polled like the lists, so that a queued reply shows when it leaves; left out while a load is
  // under way, which would otherwise never end where each takes longer than the time between two.
  usePoll((ownRefresh) => { if (!loading.current) void load(ownRefresh) })

  // The queue is read on its own, and may know of a change before the ticket does: the ticket is
  // then read at once, so that its band and its row do not say two things.
  const rowIsNewer = row !== null && ticket !== null && Date.parse(row.updated_at) > Date.parse(ticket.updated_at)
  useEffect(() => {
    if (!rowIsNewer) return
    const again = setTimeout(() => void load(true), 0)
    return () => clearTimeout(again)
  }, [rowIsNewer, load])

  useEffect(() => {
    // The agent's unsent text, from when they last left this ticket.
    let gone = false
    getDraft(number).then((saved) => {
      if (gone || touched.current) return
      draftRead.current = true
      if (saved) {
        const picked = pickedMode.current
        setDraft(saved.body)
        setChosen(picked ?? saved.mode)
        askCaret(false)
        known({ mode: saved.mode, body: saved.body })
        if (picked !== null) keep({ mode: picked, body: saved.body })
      } else {
        known({ mode: 'reply', body: '' })
      }
    }, (error) => fail(error, setDraftError))
    return () => { gone = true }
  }, [number, fail, known, keep, askCaret])

  useEffect(() => {
    listCustomers().then(setCustomers, (error) => fail(error, setActionError))
  }, [fail])

  // The agents with access to the ticket's customer, read again when the ticket moves to another.
  const customerId = ticket?.customer.id
  useEffect(() => {
    if (customerId === undefined) return
    let gone = false
    listAssignableAgents(number).then((offered) => {
      if (!gone) setAgents(offered)
    }, (error) => fail(error, setControlError))
    return () => { gone = true }
  }, [number, customerId, fail])

  /** After a change made by one of the parts below: reloads the ticket and the lists. */
  const changed = useCallback(async () => {
    await load()
    onChanged()
  }, [load, onChanged])

  /**
   * After a change of the ticket's linked assets, or a decision on one of its proposals. A
   * proposal decided on and an asset unlinked go away with the button that was pressed: the
   * keyboard then goes on from `part`, the part of the context it was in, or from the whole context
   * when that went too, rather than from the top of the page.
   */
  const contextChanged = useCallback(async (part?: HTMLElement | null) => {
    await changed()
    requestAnimationFrame(() => {
      if (document.activeElement !== document.body) return
      const next = part?.isConnected ? part : context.current
      next?.focus({ preventScroll: true })
    })
  }, [changed])

  /**
   * Runs a change, then reloads the ticket and the lists. Returns whether it succeeded; `show` shows
   * why it did not, where the change was asked for.
   */
  async function change(action: () => Promise<void>, show: (error: unknown) => void): Promise<boolean> {
    setBusy(true)
    show(null)
    try {
      await action()
      return true
    } catch (error) {
      fail(error, show)
      return false
    } finally {
      // Held until the ticket shows the change: a choice made before would start from the old value.
      await load()
      setBusy(false)
      onChanged()
    }
  }

  /** Puts an accepted draft reply into the composer, in reply mode; it is not sent. */
  function takeDraft(addon: string, body: string) {
    setDraft(body)
    setChosen('reply')
    setDraftFrom(addon)
    // Accepting saved it as this agent's draft; saving it again, after any save still on its way,
    // makes sure an older text typed before cannot land last.
    keep({ mode: 'reply', body })
    keeper.flush()
    askCaret(true)
  }

  if (!ticket) {
    return (
      <div className="ticket">
        <PageHead back={{ href: backHref, label: t('ticket.back') }} />
        {loadError !== null && <p className="error" role="alert">{errorText(loadError)}</p>}
      </div>
    )
  }

  const closed = ticket.state === 'closed'
  const requester = ticket.requester
  // Notes on a parent are about every customer the failure affects: a limited agent neither sees
  // nor writes them there.
  const notesClosed = ticket.is_parent && !allCustomers
  const mayWrite: MayWrite = { reply: can('tickets.reply'), note: canWork && !notesClosed }
  const canReply = replyPossible(ticket, mayWrite)
  const writable = mayWrite.note || canReply

  /** Makes the composer write a reply or a note, with the text that is in it. */
  function choose(picked: DraftMode) {
    if (!ticket) return
    const mode = composerMode(ticket, picked, mayWrite)
    pickedMode.current = mode
    setChosen(picked)
    // Until the agent's draft is read the text in the composer is not theirs to save.
    if (touched.current || draftRead.current) keep({ mode, body: draft })
  }

  return (
    <div className="ticket">
      <PageHead back={{ href: backHref, label: t('ticket.back') }}
        above={<TicketAbout ticket={ticket} />} title={ticket.title} />
      {loadError !== null && <p className="error" role="alert">{errorText(loadError)}</p>}

      <div className="conversation">
        <TurnBand ticket={ticket} now={now} write={writable ? { reply: canReply && !keeper.held, note: mayWrite.note && !keeper.held } : null}
          onWrite={(mode) => {
            choose(mode)
            askCaret(true)
          }} />
        <TicketControls ticket={ticket} now={now} agents={agents} busy={busy}
          onChange={(action) => change(action, setControlError)} onSignedOut={onSignedOut} />
        {controlError !== null && <p className="error" role="alert">{errorText(controlError)}</p>}
        {historyError !== null && (
          <p className="error" role="alert">{t('entry.changesNotRead', { error: errorText(historyError) })}</p>
        )}
        <Conversation ticket={ticket} history={history} />

        {closed && (
          <p className="closed-notice">{t('ticket.closedNotice')}</p>
        )}
        {draftError !== null && <p className="error" role="alert">{errorText(draftError)}</p>}
        {!writable && <p className="notice" ref={notice} tabIndex={-1}>{t(canWork && notesClosed ? 'composer.parentNotesNeedAllCustomers' : 'composer.notAllowed')}</p>}
        {/* An add-on's draft is there to read, or to discard, also where nothing can be written. */}
        {!writable && (
          <ReplyDrafts ticket={ticket} usable={false} draftInUse={false}
            onDiscarded={() => notice.current?.focus()} onChanged={changed} onSignedOut={onSignedOut} />
        )}
        {writable && (
          <Composer ticket={ticket} mayWrite={mayWrite} body={draft} chosen={chosen} draftFrom={draftFrom}
            caretAsked={caretAsked} saveState={keeper.saveState}
            onBody={(body) => {
              touched.current = true
              setDraft(body)
              if (!body.trim()) setDraftFrom(null)
              keep({ mode: composerMode(ticket, chosen, mayWrite), body })
            }}
            onChoose={choose}
            onLeave={keeper.flush}
            onBeforeSend={keeper.hold}
            onSendFailed={keeper.release}
            onDone={(mode) => {
              // Sending cleared the draft on the core.
              known({ mode, body: '' })
              setDraftFrom(null)
              setDraftError(null)
              void load()
              onChanged()
            }}
            onTakeDraft={takeDraft}
            onChanged={changed}
            onSignedOut={onSignedOut} />
        )}
      </div>

      <section className="ticket-side" aria-label={t('ticket.context')} ref={context} tabIndex={-1}>
        {requester && <RequesterCard key={requester.id} ticket={ticket} requester={requester} onSignedOut={onSignedOut} />}
        <AssetsOnTicket ticket={ticket} onChanged={contextChanged} onAttempted={changed} onSignedOut={onSignedOut} />
        <TicketProposals ticket={ticket} onChanged={contextChanged} onSignedOut={onSignedOut} />

        <section className="panel" aria-labelledby={`${id}-details`}>
          <h2 id={`${id}-details`}>{t('ticket.details')}</h2>
          <dl className="label-values">
            <div>
              <dt>{t('ticket.customer')}</dt>
              <dd>
                {ticket.customer.name}{' '}
                {/* Offered only when there is another customer to move it to: an agent whose customer
                    access holds this customer alone has none. */}
                {!closed && !moving && can('tickets.move') && customers?.some((c) => c.id !== ticket.customer.id) && (
                  <button type="button" className="link" disabled={busy} onClick={() => setMoving(true)}>
                    {t('ticket.changeCustomer')}
                  </button>
                )}
              </dd>
            </div>
            {/* A requester has their card above. */}
            {!requester && (
              <div>
                <dt>{t('ticket.requester')}</dt>
                <dd><span className="muted">{t('ticket.noRequester')}</span></dd>
              </div>
            )}
            <div>
              <dt>{t('ticket.opened')}</dt>
              <dd className="when">
                {formatTime(ticket.created_at)} {originWords(ticket, t)}
              </dd>
            </div>
            {ticket.follows && (
              <div>
                <dt>{t('ticket.follows')}</dt>
                <dd><FollowedTicket followed={ticket.follows} /></dd>
              </div>
            )}
            {ticket.followed_by.length > 0 && (
              <div>
                <dt>{t('ticket.followedBy')}</dt>
                <dd>
                  <ul className="items">
                    {ticket.followed_by.map((following) => (
                      <li key={following.number}><FollowedTicket followed={following} /></li>
                    ))}
                  </ul>
                </dd>
              </div>
            )}
          </dl>
          {moving && (
            <MoveCustomer ticket={ticket} customers={customers} busy={busy} onCancel={() => setMoving(false)}
              onSignedOut={onSignedOut}
              onMove={async (customerId, requesterMove) => {
                let result: Moved | null = null
                const ok = await change(async () => {
                  result = await moveTicket(number, customerId, requesterMove)
                }, setActionError)
                if (ok) {
                  setMoving(false)
                  setMoved(result)
                }
              }} />
          )}
          {moved !== null && (
            <p className="done" role="status">
              {moved.moved > 1 ? t('ticket.movedWithRequester', { count: moved.moved }) : t('ticket.moved')}
              {moved.unlinked > 0 && <> {t('ticket.unlinked', { count: moved.unlinked })}</>}
            </p>
          )}
          {actionError !== null && <p className="error" role="alert">{errorText(actionError)}</p>}
        </section>

        <TicketServices ticket={ticket} onChanged={changed} onSignedOut={onSignedOut} />
        <TicketFamily ticket={ticket} onChanged={changed} onSignedOut={onSignedOut} />
      </section>
    </div>
  )
}

/** Moves the ticket to the right customer, and says what happens to the requester. */
function MoveCustomer({ ticket, customers, busy, onCancel, onMove, onSignedOut }: {
  ticket: TicketDetail
  customers: CustomerEntry[] | null
  busy: boolean
  onCancel: () => void
  onMove: (customerId: string, requester: 'move' | 'remove') => Promise<void>
  onSignedOut: () => void
}) {
  const { t, errorText } = useI18n()
  const [customerId, setCustomerId] = useState('')
  const [requesterMove, setRequesterMove] = useState<'move' | 'remove'>('move')
  const id = useId()
  const requester = ticket.requester
  const others = requester ? requester.ticket_count - 1 : 0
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
  const target = customers?.find((c) => c.id === customerId)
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
    if (customerId) void onMove(customerId, requesterMove)
  }

  return (
    <form className="move" onSubmit={submit}>
      <label htmlFor={`${id}-customer`}>{t('move.to')}</label>
      <select id={`${id}-customer`} value={customerId} onChange={(e) => setCustomerId(e.target.value)}>
        <option value="">{t('customer.choose')}</option>
        {customers?.filter((c) => c.id !== ticket.customer.id).map((c) => (
          <option key={c.id} value={c.id}>{c.is_help_desk ? t('customer.helpDesk', { name: c.name }) : c.name}</option>
        ))}
      </select>
      {requester && (
        <fieldset>
          <legend>{t('move.requesterBelongs', { email: requester.email, customer: ticket.customer.name })}</legend>
          <label>
            <input type="radio" name={`${id}-requester`} checked={requesterMove === 'move'}
              onChange={() => setRequesterMove('move')} />
            {others > 0
              ? t('move.requesterTooWithTickets', { count: others })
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
          heading={others > 0 ? t('move.willUnlinkWithRequester') : t('move.willUnlink')} />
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
        <button type="submit" disabled={busy || !customerId}>{t('move.submit')}</button>
      </div>
    </form>
  )
}
