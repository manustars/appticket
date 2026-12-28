import { useCallback, useEffect, useId, useRef, useState } from 'react'
import { flushSync } from 'react-dom'
import {
  getDraft,
  getTicket,
  getTicketHistory,
  listAssignableAgents,
  Unauthorized,
  type AgentEntry,
  type DraftMode,
  type OwnRefresh,
  type TicketChange,
  type TicketDetail,
  type TicketState,
  type TicketSummary,
} from './api/client'
import { useI18n } from './i18n/context'
import { AssetsOnTicket } from './AssetsOnTicket'
import { Composer, type CaretRequest } from './Composer'
import { composerMode, draftOf, noteInReply, replyInNote, replyPossible, solutionMode, whyNotResolve, writtenAs, type MayWrite } from './composerRules'
import { Conversation } from './Conversation'
import { useDraftKeeper } from './drafts'
import { PageHead } from './PageHead'
import { ReplyDrafts, TicketProposals } from './Proposals'
import { RequesterCard } from './RequesterCard'
import { useSession } from './session'
import { TicketDetails } from './TicketDetails'
import { DeadlineLine, TicketAbout, TicketControls, TurnBand } from './TicketHead'
import { TicketFamily, TicketFollows, TicketServices } from './TicketLinks'
import { goesOnWaiting, send, type Change, type Standing } from './ticketChanges'
import { usePoll } from './usePoll'
import { lastEnded, type Made, type Undoing } from './useUndo'
import { sameReason } from './waitingWords'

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
  /** The undoings under way, and the last one of each ticket. */
  undoings: readonly Undoing[]
  /** Called once the state or the assignee was changed here, to say so and offer to undo it. */
  onUndoable: (made: Made) => void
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

export function TicketView({ number, backHref, now, row, onRead, undoings, onUndoable, onChanged, onSignedOut }: Props) {
  const { t, errorText } = useI18n()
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
  // A failed change of the controls under the title, or a failed read of the agents to assign: shown
  // under them. A failed read of the agent's draft: shown by the composer.
  const [controlError, setControlError] = useState<unknown>(null)
  const [draftError, setDraftError] = useState<unknown>(null)
  const [changing, setChanging] = useState(false)
  // Until the ticket is read after the undoings of its changes, its controls wait, as for a change.
  const here = undoings.filter((undoing) => undoing.number === number)
  const undoing = here.some(({ endedAs }) => endedAs === null)
  const undone = lastEnded(here)
  const [undoneRead, setUndoneRead] = useState(undone)
  const busy = changing || undoing || undone > undoneRead
  // Only the latest load may update the view: a slow poll must not overwrite a newer answer.
  const latest = useRef(0)
  const lastRead = useRef<TicketDetail | null>(null)
  // The composer's text and mode live here, so that an accepted draft reply can be put into it.
  const [draft, setDraft] = useState('')
  // null until the agent picks: reply when there is a requester, else note.
  const [chosen, setChosen] = useState<DraftMode | null>(null)
  // The state the agent chose for the ticket once the text is sent; null until they do.
  const [then, setThen] = useState<TicketState | null>(null)
  // What the text in the composer is (`writtenAs`), which it stays when the composer's mode changes.
  const [written, setWritten] = useState<DraftMode | null>(null)
  const resolveHint = useId()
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
          lastRead.current = detail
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

  useEffect(() => {
    if (undoing || undone <= undoneRead) return
    let gone = false
    const again = setTimeout(() => void load().then(() => { if (!gone) setUndoneRead(undone) }), 0)
    return () => {
      gone = true
      clearTimeout(again)
    }
  }, [undoing, undone, undoneRead, load])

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
        const mode = picked ?? saved.mode
        const written = writtenAs(null, saved.mode, saved.body)
        setChosen(mode)
        setWritten(written)
        askCaret(false)
        known({ mode: saved.mode, body: saved.body })
        if (picked !== null) keep(draftOf(mode, written, saved.body))
      } else {
        known({ mode: 'reply', body: '' })
      }
    }, (error) => fail(error, setDraftError))
    return () => { gone = true }
  }, [number, fail, known, keep, askCaret])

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
   * After a change made in the context: when what the keyboard was on went away with it, or cannot be
   * pressed any more, the keyboard goes on from the first of `parts` that is still there and takes
   * it, or from the whole context, rather than from the top of the page. It is looked at once what
   * the change did is drawn, which an effect is.
   */
  const [keyboardParts, setKeyboardParts] = useState<(HTMLElement | null | undefined)[] | null>(null)
  const keepKeyboard = useCallback((...parts: (HTMLElement | null | undefined)[]) => setKeyboardParts(parts), [])
  useEffect(() => {
    if (!keyboardParts) return
    const focused = document.activeElement
    if (focused && focused !== document.body && !focused.matches(':disabled')) return
    const next = keyboardParts.find((part) => part?.isConnected && !part.matches(':disabled')) ?? context.current
    next?.focus({ preventScroll: true })
  }, [keyboardParts])

  /** After a change made by one of the context's cards; `parts` as for `keepKeyboard`. */
  const contextChanged = useCallback(async (...parts: (HTMLElement | null | undefined)[]) => {
    await changed()
    keepKeyboard(...parts)
  }, [changed, keepKeyboard])

  /**
   * Runs a change, then reloads the ticket and the lists. Returns whether it succeeded; `show` shows
   * why it did not, where the change was asked for.
   */
  async function change(action: () => Promise<void>, show: (error: unknown) => void): Promise<boolean> {
    setChanging(true)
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
      setChanging(false)
      onChanged()
    }
  }

  /**
   * Changes the state or the assignee of the ticket, and has it said with the way to undo it. The
   * ticket is read before too: the page's may be some seconds old, and what is put back is what
   * there was. One that cannot be read then is taken as the page has it. Another reason for a waiting
   * ticket whose reason is no longer the page's is not sent: the agent did not see what it replaces,
   * and the question it was given to says so once the ticket is read (TicketHead.tsx).
   */
  async function changeUndoably(to: Change): Promise<boolean> {
    if (!ticket) return false
    let before: Standing = ticket
    let overtaken = false
    const done = await change(async () => {
      before = await getTicket(number).catch(() => before)
      overtaken = 'state' in to && goesOnWaiting(ticket.state, to.state.state)
        && before.state === 'waiting' && !sameReason(before, ticket)
      if (!overtaken) await send(number, to)
    }, setControlError)
    if (!done || overtaken) return false
    onUndoable({ number, change: to, before, after: lastRead.current })
    return true
  }

  /** Puts an accepted draft reply into the composer, in reply mode; it is not sent. */
  function takeDraft(addon: string, body: string) {
    setDraft(body)
    setChosen('reply')
    setWritten('reply')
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
  const mode = composerMode(ticket, chosen, mayWrite, written)
  const writable = mayWrite.note || canReply
  const cannotResolve = whyNotResolve(ticket, canWork, mayWrite)
  const resolveHintShown = cannotResolve !== null && (canWork || writable)

  /** Makes the composer write a reply or a note, with the text that is in it. */
  function choose(picked: DraftMode) {
    if (!ticket) return
    const mode = composerMode(ticket, picked, mayWrite)
    pickedMode.current = mode
    setChosen(picked)
    // Until the agent's draft is read the text in the composer is not theirs to save.
    if (touched.current || draftRead.current) {
      // Without mail a reply is kept as one until it is edited as a note, so that who comes back
      // does not find it as a note unsaid.
      keep(replyInNote(ticket, mode, written) ? { mode: 'reply', body: draft } : draftOf(mode, written, draft))
    }
  }

  /** Opens the composer for the solution the ticket is resolved with, on the text that is in it. */
  function askForSolution() {
    if (!ticket || keeper.held) return
    choose(solutionMode(ticket))
    setThen('resolved')
    askCaret(true)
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
        <DeadlineLine ticket={ticket} now={now} />
        <TicketControls ticket={ticket} now={now} agents={agents} busy={busy}
          onChange={(action) => change(action, setControlError)} onUndoableChange={changeUndoably} onResolve={askForSolution}
          onOtherState={() => setThen((asked) => (asked === 'resolved' ? null : asked))}
          mayResolve={cannotResolve === null} resolveHint={resolveHintShown ? resolveHint : undefined} onSignedOut={onSignedOut} />
        {/* Who can only read is told so below. */}
        {resolveHintShown && <p className="hint" id={resolveHint}>{t(`ticket.cannotResolve.${cannotResolve}`)}</p>}
        {controlError !== null && <p className="error" role="alert">{errorText(controlError)}</p>}
        {historyError !== null && (
          <p className="error" role="alert">{t('entry.changesNotRead', { error: errorText(historyError) })}</p>
        )}
        <Conversation ticket={ticket} writable={writable} history={history} />

        {closed && (
          <p className="notice">{t('ticket.closedNotice')}</p>
        )}
        {draftError !== null && <p className="error" role="alert">{errorText(draftError)}</p>}
        {!writable && <p className="notice" ref={notice} tabIndex={-1}>{t(canWork && notesClosed ? 'composer.parentNotesNeedAllCustomers' : mayWrite.reply && !closed && !ticket.can_send_mail ? 'composer.noMailToReplyBy' : 'composer.notAllowed')}</p>}
        {/* An add-on's draft is there to read, or to discard, also where nothing can be written. */}
        {!writable && (
          <ReplyDrafts ticket={ticket} usable={false} draftInUse={false}
            onDiscarded={() => notice.current?.focus()} onChanged={changed} onSignedOut={onSignedOut} />
        )}
        {writable && (
          <Composer ticket={ticket} mayWrite={mayWrite} mayResolve={cannotResolve === null} body={draft} mode={mode} draftFrom={draftFrom}
            then={then} wasNote={noteInReply(mode, written)} wasReply={replyInNote(ticket, mode, written)} onThen={setThen}
            caretAsked={caretAsked} saveState={keeper.saveState}
            onBody={(body) => {
              touched.current = true
              setDraft(body)
              if (!body.trim()) setDraftFrom(null)
              const now = writtenAs(written, mode, body)
              setWritten(now)
              keep(draftOf(mode, now, body))
            }}
            onChoose={choose}
            onLeave={keeper.flush}
            onBeforeSend={keeper.hold}
            onSendFailed={keeper.release}
            onDone={(mode) => {
              // Sending cleared the draft on the core.
              known({ mode, body: '' })
              setThen(null)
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

        <TicketDetails ticket={ticket} busy={busy} onChange={change} keepKeyboard={keepKeyboard} onSignedOut={onSignedOut} />
        <TicketFollows ticket={ticket} />
        <TicketServices ticket={ticket} onChanged={contextChanged} onSignedOut={onSignedOut} />
        <TicketFamily ticket={ticket} onChanged={contextChanged} onSignedOut={onSignedOut} />
      </section>
    </div>
  )
}
