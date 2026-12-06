// Reading an asset's remote sessions and refused attempts for its page, 20 at a time.
import { useCallback, useEffect, useRef, useState } from 'react'
import { listAssetRemoteSessions, Unauthorized, type AssetRemoteSession, type OwnRefresh } from './api/client'

/** How many the core gives at once (`remote_access::PAGE`). */
export const remoteSessionsPage = 20

/** The entries read so far, and what reads the ones before them. */
interface Read {
  entries: AssetRemoteSession[]
  /** The core's `next`, null when there are no older ones. */
  next: string | null
  /** How many pages they are. */
  pages: number
}

export interface AssetRemoteSessionsList {
  /** Null until the first page has come. */
  read: Read | null
  error: unknown
  /** Reads again, from the most recent, as many pages as are shown or asked for. */
  reload: (ownRefresh?: OwnRefresh) => Promise<void>
  /** Shows the 20 before the last shown. */
  more: () => Promise<void>
  busy: boolean
}

/**
 * The asset's remote sessions, the first 20 once the page opens and 20 more at each request. Every
 * read starts from the most recent and reads every page shown, and the one asked for with Show 20
 * more from the moment it is asked, so that one recorded meanwhile shows first, none is shown
 * twice, and an answer is shown only if no read began after it without losing what was asked.
 * The page is mounted again for another asset, so the asset never changes here.
 */
export function useAssetRemoteSessions(assetId: string, onSignedOut: () => void): AssetRemoteSessionsList {
  const [read, setRead] = useState<Read | null>(null)
  const [error, setError] = useState<unknown>(null)
  const [busy, setBusy] = useState(false)
  const latest = useRef(0)
  // How many pages a read that begins now reads.
  const wanted = useRef(1)
  const shown = useRef<Read | null>(null)
  useEffect(() => {
    shown.current = read
  })

  const reload = useCallback(async (ownRefresh: OwnRefresh = false) => {
    const mine = ++latest.current
    const pages = wanted.current
    try {
      const entries: AssetRemoteSession[] = []
      let next: string | null = null
      let count = 0
      do {
        const answer = await listAssetRemoteSessions(assetId, next, ownRefresh)
        entries.push(...answer.remote_sessions)
        next = answer.next ?? null
        count++
      } while (next && count < pages)
      if (mine !== latest.current) return
      // No read began after this one, so nothing more was asked meanwhile.
      wanted.current = count
      setRead({ entries, next, pages: count })
      setError(null)
    } catch (e) {
      if (mine !== latest.current) return
      if (e instanceof Unauthorized) onSignedOut()
      else setError(e)
    }
  }, [assetId, onSignedOut])

  const more = useCallback(async () => {
    const before = shown.current
    if (!before?.next) return
    wanted.current = before.pages + 1
    setBusy(true)
    try {
      await reload()
    } finally {
      setBusy(false)
    }
  }, [reload])

  useEffect(() => {
    const first = setTimeout(() => void reload(), 0)
    return () => clearTimeout(first)
  }, [reload])

  return { read, error, reload, more, busy }
}
