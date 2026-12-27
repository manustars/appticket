// Which toast is shown and which wait behind it (Toast.tsx). A toast takes the place of the one
// shown, but for one whose button is about to be pressed and for a refusal, which keeps its whole
// time to be read: it then waits, the latest alone. A refusal goes before those that wait, and a
// toast it takes the place of with its button unpressed comes back after it. One that yields, such
// as the word that an undoing is done, takes no place: it is shown when the others had their time.

interface Lined {
  action?: unknown
  rank?: 'refusal' | 'yields'
}

export interface Line<T extends Lined> {
  shown: T | null
  /** What comes next, in order: the refusals, then at most one of no rank, then one that yields. */
  waiting: readonly T[]
}

/** The line once `toast` comes; `inUse` says that the button of the one shown is about to be pressed. */
export function come<T extends Lined>({ shown, waiting }: Line<T>, toast: T, inUse: boolean): Line<T> {
  const refusals = waiting.filter(({ rank }) => rank === 'refusal')
  const plain = waiting.filter(({ rank }) => !rank)
  const yielding = waiting.filter(({ rank }) => rank === 'yields')
  const stays = shown?.rank === 'refusal' || (shown?.action !== undefined && inUse)
  if (toast.rank === 'yields') {
    return shown?.action || stays || waiting.length > 0
      ? { shown, waiting: [...refusals, ...plain, toast] } : { shown: toast, waiting }
  }
  if (toast.rank === 'refusal') {
    if (stays) return { shown, waiting: [...refusals, toast, ...plain, ...yielding] }
    const back = shown?.action && plain.length === 0 ? [shown] : plain
    return { shown: toast, waiting: [...refusals, ...back, ...yielding] }
  }
  return stays ? { shown, waiting: [...refusals, toast, ...yielding] } : { shown: toast, waiting }
}

/** The line once the toast shown is gone. */
export const gone = <T extends Lined>({ waiting: [next, ...waiting] }: Line<T>): Line<T> => ({ shown: next ?? null, waiting })

/** The line once the button of the toast shown is no longer about to be pressed. */
export function letGo<T extends Lined>(line: Line<T>): Line<T> {
  const { shown, waiting: [next, ...waiting] } = line
  return shown?.action && next && next.rank !== 'yields' ? come({ shown, waiting }, next, false) : line
}
