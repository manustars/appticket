// When the agent's session ends, as the core last said, and why it ended once the core no longer
// knows it (ADR 0013).
import type { TimeLeft } from './api/client'

/** When the session ends by each limit, in the browser's milliseconds, as the core last said. */
export interface Deadlines {
  inactivity: number
  maximum: number
}

/** Why a session ended on its own, which the sign-in page tells the agent. */
export type EndReason = 'inactivity' | 'maximum'

/**
 * How long before a deadline a refusal still counts as the session reaching it: the time an answer
 * takes to arrive, by which the browser's deadlines come late.
 */
const slackMs = 15_000

export const deadlinesFrom = (left: TimeLeft, now: number): Deadlines => ({
  inactivity: now + left.inactivity_seconds * 1000,
  maximum: now + left.maximum_seconds * 1000,
})

/**
 * Why a session the core no longer knows ended, from the deadlines it last gave: the first one
 * reached. Null when it ended before either, as when the agent was deactivated or their password
 * changed, or when the core never said.
 */
export function endReason(deadlines: Deadlines | null, now: number): EndReason | null {
  if (!deadlines) return null
  const reached = (['inactivity', 'maximum'] as const)
    .filter((limit) => now >= deadlines[limit] - slackMs)
    .sort((a, b) => deadlines[a] - deadlines[b])
  return reached[0] ?? null
}
