// The toast that names a change of a ticket's state or assignee, with Undo while it can be undone.
// Undoing sends the change that puts back what there was, as any change is sent, so the core
// judges it anew; it acts on the ticket the toast names, whatever is open by then. Held by the desk
// (App.tsx), as the toast outlives the ticket's page and the bench's.
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react'
import { getTicket, setAssignee, setState, Unauthorized } from './api/client'
import { useI18n } from './i18n/context'
import type { Session } from './session'
import { leftBy, stillAsLeft, undoOf, type Change, type Standing } from './ticketChanges'
import { useToast } from './toastContext'

/** Asks the core for `change` on the ticket. */
export const send = (number: number, change: Change): Promise<void> =>
  ('state' in change ? setState(number, change.state) : setAssignee(number, change.assignee?.id ?? null))

/** A change made: what the ticket had before it, and as read after it, or null when that failed. */
export interface Made {
  number: number
  change: Change
  before: Standing
  after: Standing | null
}

/** An undoing: under way, or `over`, whatever came of it, when the ticket is to be read again. */
export interface Undoing {
  id: number
  number: number
  over: boolean
}

export function useUndo(session: Session, onChanged: () => void, onSignedOut: () => void) {
  const { t, errorText } = useI18n()
  const toast = useToast()
  const [undoing, setUndoing] = useState<Undoing | null>(null)
  const lastId = useRef(0)
  // The toasts go with the desk, and none comes after it: whoever signs in next is not offered to
  // undo what another did. Null once the desk is gone; else what takes each off the page.
  const toasts = useRef<(() => void)[] | null>(null)
  useEffect(() => {
    toasts.current = []
    return () => {
      toasts.current?.forEach((withdraw) => withdraw())
      toasts.current = null
    }
  }, [])

  async function undo(number: number, back: Change, left: ReturnType<typeof leftBy>) {
    const id = ++lastId.current
    setUndoing({ id, number, over: false })
    let message: string
    try {
      if (stillAsLeft(left, await getTicket(number))) {
        await send(number, back)
        message = 'state' in back ? t('undo.stateBack', { number, state: t(`state.${back.state.state}`) })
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
    if (!toasts.current) return
    toast({ message })
    setUndoing({ id, number, over: true })
    onChanged()
  }

  const latestUndo = useRef(undo)
  useLayoutEffect(() => {
    latestUndo.current = undo
  })

  /** Names a change made, and offers to undo it where it can be. */
  const changed = useCallback(({ number, change, before, after }: Made) => {
    if (!toasts.current) return
    const back = undoOf(change, before, session)
    const left = leftBy(change, after)
    const message = 'assignee' in change
      ? change.assignee ? t('undo.assigned', { number, name: change.assignee.name }) : t('undo.unassigned', { number })
      : change.state.state === 'closed' ? t('undo.closed', { number })
        : t('undo.state', { number, state: t(`state.${change.state.state}`) })
    toasts.current.push(toast({
      message,
      action: back ? { label: t('undo.label'), run: () => void latestUndo.current(number, back, left) } : undefined,
    }))
  }, [session, t, toast])

  return { undoing, changed }
}
