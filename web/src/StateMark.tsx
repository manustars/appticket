// State marks: a ticket's state, an asset's state, and how mail and signing in go, as a shape with
// its word (span.state and .asset-state in index.css). The shape and the word say the state; its
// colour only repeats it.
// A ticket's state shown as text is the mark here everywhere. An asset's is wherever the mark is
// all there is to it; two places still write .asset-state by hand, for what they add to it: what
// one add-on says of an asset (AssetStateWord.tsx), and the shape beside a live detail
// (LiveDetails.tsx).
import type { ReactNode } from 'react'
import type { TicketState } from './api/client'
import { useI18n } from './i18n/context'

/**
 * A ticket's state: a filled dot for Open, a ring for Waiting, a filled square for Resolved, a
 * hollow square for Closed, then the state's word. `shapeOnly` draws the shape alone, hidden from
 * screen readers, beside words that already say the state, as on the open ticket's band. `words` says
 * more than the state's word, in its place: the portal's, what a waiting ticket waits for.
 */
export function TicketStateMark({ state, shapeOnly = false, words }: {
  state: TicketState
  shapeOnly?: boolean
  words?: string | null
}) {
  const { t } = useI18n()
  if (shapeOnly) return <span className={`state ${state}`} aria-hidden="true" />
  return <span className={`state ${state}`}>{words ?? t(`state.${state}`)}</span>
}

/**
 * An asset's state: a diamond for a problem, a triangle for a warning, a ring for not answering, a
 * dot for fine, then its word, which the caller gives; `none` has no shape, only the words that say
 * why there is no state.
 */
export function AssetStateMark({ state, children }: {
  state: 'ok' | 'warning' | 'problem' | 'no_answer' | 'none'
  children: ReactNode
}) {
  return <span className={`asset-state state-${state}`}>{children}</span>
}

/**
 * How mail or a way to sign in goes: a dot for working or on, a diamond for failing, a triangle for
 * what asks for attention soon, a ring for waiting, nothing done yet or not known, a hollow square
 * for off or not configured, then its word, which the caller gives. The shapes are the asset
 * states'.
 */
export function WorkingStateMark({ state, children }: {
  state: 'on' | 'failing' | 'warning' | 'idle' | 'off'
  children: ReactNode
}) {
  return <span className={`asset-state state-${workingShapes[state]}`}>{children}</span>
}

const workingShapes = { on: 'ok', failing: 'problem', warning: 'warning', idle: 'no_answer', off: 'off' } as const
