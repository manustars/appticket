// The toast that names a change of a ticket's state or assignee, with Undo while it can be undone.
// Undoing sends the change that puts back what there was, as any change is sent, so the core
// judges it anew; it acts on the ticket the toast names, whatever is open by then. Held by the desk
// (App.tsx), as the toast outlives the ticket's page and the bench's.
import { useCallback, useLayoutEffect, useRef, useState } from 'react'
import { getTicket, Unauthorized, type StateChange, type TicketState } from './api/client'
import { useI18n } from './i18n/context'
import type { Session } from './session'
import { goesOnWaiting, leftBy, send, stillAsLeft, undoOf, type Change, type Left, type Standing } from './ticketChanges'
import { useToast } from './toastContext'
import { waitingWords } from './waitingWords'

/**
 * A change made: what the ticket had `before` it, and `after` as its page last read it, which is not
 * after the change where that reading failed (leftBy tells).
 */
export interface Made {
  number: number
  change: Change
  before: Standing
  after: Standing | null
}

/** An undoing of a change of ticket `number`. */
export interface Undoing {
  id: number
  number: number
  /**
   * Null while under way. Once ended, whatever came of it, 1 for the first of all to end, 2 for the
   * second and so on: a greater one than before says that the ticket is to be read again.
   */
  endedAs: number | null
}

/** The `endedAs` of the last of `undoings` to end; 0 when none did. */
export const lastEnded = (undoings: readonly Undoing[]) => Math.max(0, ...undoings.map(({ endedAs }) => endedAs ?? 0))

export function useUndo(session: Session, onChanged: () => void, onSignedOut: () => void) {
  const { t, locale, errorText } = useI18n()
  const toast = useToast()
  const [undoings, setUndoings] = useState<readonly Undoing[]>([])
  const lastId = useRef(0)
  const ended = useRef(0)

  /** The words for a change, `from` one state, that is only of what the ticket waits for; null for any other. */
  const reasonWords = useCallback((
    key: 'undo.reason' | 'undo.reasonBack', number: number, from: TicketState, to: StateChange,
  ) => {
    const reason = goesOnWaiting(from, to.state) ? waitingWords(to, { t, locale }) : null
    return reason === null ? null : t(key, { number, reason })
  }, [t, locale])

  async function undo(number: number, back: Change, left: Left) {
    const id = ++lastId.current
    setUndoings((all) => [...all.filter((one) => one.endedAs === null || one.number !== number), { id, number, endedAs: null }])
    let message: string
    let undone = false
    try {
      if (stillAsLeft(left, await getTicket(number))) {
        await send(number, back)
        undone = true
        message = 'state' in back
          ? ('state' in left.change ? reasonWords('undo.reasonBack', number, left.change.state.state, back.state) : null)
            ?? t('undo.stateBack', { number, state: t(`state.${back.state.state}`) })
          : back.assignee ? t('undo.assignedBack', { number, name: back.assignee.name })
            : t('undo.unassignedBack', { number })
      } else {
        message = t('undo.changedSince', { number })
      }
    } catch (error) {
      if (error instanceof Unauthorized) {
        onSignedOut()
        return
      }
      message = t('undo.failed', { number, error: errorText(error) })
    }
    toast({ message, rank: undone ? 'yields' : 'refusal' })
    const endedAs = ++ended.current
    setUndoings((all) => all.map((one) => (one.id === id ? { ...one, endedAs } : one)))
    onChanged()
  }

  const latestUndo = useRef(undo)
  useLayoutEffect(() => {
    latestUndo.current = undo
  })

  /** Names a change made, and offers to undo it where it can be. */
  const changed = useCallback(({ number, change, before, after }: Made) => {
    const back = undoOf(change, before, session)
    const left = leftBy(change, after)
    const message = 'assignee' in change
      ? change.assignee ? t('undo.assigned', { number, name: change.assignee.name }) : t('undo.unassigned', { number })
      : change.state.state === 'closed' ? t('undo.closed', { number })
        : reasonWords('undo.reason', number, before.state, change.state) ?? t('undo.state', { number, state: t(`state.${change.state.state}`) })
    toast({
      message,
      action: back ? { label: t('undo.label'), run: () => void latestUndo.current(number, back, left) } : undefined,
    })
  }, [session, t, toast, reasonWords])

  return { undoings, changed }
}
