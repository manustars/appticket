// Reading an asset's remote sessions and refused attempts for its page, 20 at a time.
import { useCallback, useEffect, useRef, useState } from 'react'
import { listAssetRemoteSessions, Unauthorized, type AssetRemoteSession, type OwnRefresh } from './api/client'

/** How many the core gives at once (`remote_access::PAGE`). */
export const remoteSessionsPage = 20

/** The entries read so far, and what reads the ones before them. */
interface Read {
  assetId: string
  entries: AssetRemoteSession[]
  /** The core's `next`, null when there are no older ones. */
  next: string | null
  /** How many pages they are, which a refresh reads again. */
  pages: number
}

export interface AssetRemoteSessionsList {
  /** Null until the first page has come, and for another asset than the one read. */
  read: Read | null
  error: unknown
  /** Reads again, from the most recent, as many pages as are shown. */
  reload: (ownRefresh?: OwnRefresh) => Promise<void>
  /** Reads the 20 before the last shown. */
  more: () => Promise<void>
  busy: boolean
}

/**
 * The asset's remote sessions, the first 20 once the page opens and 20 more at each request. A
 * refresh reads every page shown again from the most recent, so that one recorded meanwhile shows
 * first and none is shown twice; an answer is shown only if no read began after it.
 */
export function useAssetRemoteSessions(assetId: string, onSignedOut: () => void): AssetRemoteSessionsList {
  const [read, setRead] = useState<Read | null>(null)
  const [error, setError] = useState<unknown>(null)
  const [busy, setBusy] = useState(false)
  const latest = useRef(0)
  const shown = useRef<Read | null>(null)
  useEffect(() => {
    shown.current = read
  })

  const settle = useCallback(async (reading: () => Promise<Read>) => {
    const mine = ++latest.current
    try {
      const value = await reading()
      if (mine !== latest.current) return
      setRead(value)
      setError(null)
    } catch (e) {
      if (mine !== latest.current) return
      if (e instanceof Unauthorized) onSignedOut()
      else setError(e)
    }
  }, [onSignedOut])

  const reload = useCallback((ownRefresh: OwnRefresh = false) => settle(async () => {
    const pages = shown.current?.assetId === assetId ? shown.current.pages : 1
    const entries: AssetRemoteSession[] = []
    let next: string | null = null
    let count = 0
    do {
      const answer = await listAssetRemoteSessions(assetId, next, ownRefresh)
      entries.push(...answer.remote_sessions)
      next = answer.next ?? null
      count++
    } while (next && count < pages)
    return { assetId, entries, next, pages: count }
  }), [assetId, settle])

  const more = useCallback(async () => {
    const before = shown.current
    if (before?.assetId !== assetId || !before.next) return
    const next = before.next
    setBusy(true)
    try {
      await settle(async () => {
        const answer = await listAssetRemoteSessions(assetId, next)
        return {
          assetId,
          entries: [...before.entries, ...answer.remote_sessions],
          next: answer.next ?? null,
          pages: before.pages + 1,
        }
      })
    } finally {
      setBusy(false)
    }
  }, [assetId, settle])

  useEffect(() => {
    const first = setTimeout(() => void reload(), 0)
    return () => clearTimeout(first)
  }, [reload])

  return { read: read?.assetId === assetId ? read : null, error, reload, more, busy }
}
