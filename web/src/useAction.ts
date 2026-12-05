// What every screen does with the core: load something and keep the latest answer, run a change
// and keep the core's refusal next to the part of the screen that asked for it.
import { useCallback, useEffect, useRef, useState } from 'react'
import { Unauthorized, type OwnRefresh } from './api/client'

export interface Loaded<T> {
  /** null until the first answer arrives. */
  data: T | null
  /**
   * The last failure of the current `load`, kept as it came so that it is put into words in the
   * current language; null while another `load` has not failed yet.
   */
  error: unknown
  /** Loads again; a refresh on a timer passes true, which `load` passes on to the core. */
  reload: (ownRefresh?: OwnRefresh) => Promise<void>
}

/** Loads with `load` when it changes (keep it stable with useCallback), and on `reload`. */
export function useLoad<T>(load: (ownRefresh: OwnRefresh) => Promise<T>, onSignedOut: () => void): Loaded<T> {
  // An answer or a failure counts only for the `load` that gave it: once `load` changes (another
  // customer chosen, say), neither the old answer nor the old failure is shown as if it were the
  // new one's, so that the screen says it is loading.
  const [answer, setAnswer] = useState<{ from: (ownRefresh: OwnRefresh) => Promise<T>; value: T } | null>(null)
  const [failure, setFailure] = useState<{ from: (ownRefresh: OwnRefresh) => Promise<T>; error: unknown } | null>(null)
  // Only the latest load may update the screen: a slow answer must not overwrite a newer one.
  const latest = useRef(0)

  const reload = useCallback(async (ownRefresh: OwnRefresh = false) => {
    const mine = ++latest.current
    try {
      const value = await load(ownRefresh)
      if (mine !== latest.current) return
      setAnswer({ from: load, value })
      setFailure(null)
    } catch (e) {
      if (mine !== latest.current) return
      if (e instanceof Unauthorized) onSignedOut()
      else setFailure({ from: load, error: e })
    }
  }, [load, onSignedOut])

  useEffect(() => {
    const first = setTimeout(() => void reload(), 0)
    return () => clearTimeout(first)
  }, [reload])

  return {
    data: answer && answer.from === load ? answer.value : null,
    error: failure && failure.from === load ? failure.error : null,
    reload,
  }
}

export interface Action {
  busy: boolean
  /** The last refusal, or null. */
  error: unknown
  /** Runs `change`; returns whether it succeeded. A refusal is kept in `error`. */
  run: (change: () => Promise<void>) => Promise<boolean>
  clear: () => void
}

export function useAction(onSignedOut: () => void): Action {
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<unknown>(null)

  const run = useCallback(async (change: () => Promise<void>) => {
    setBusy(true)
    setError(null)
    try {
      await change()
      return true
    } catch (e) {
      if (e instanceof Unauthorized) onSignedOut()
      else setError(e)
      return false
    } finally {
      setBusy(false)
    }
  }, [onSignedOut])

  const clear = useCallback(() => setError(null), [])
  return { busy, error, run, clear }
}
