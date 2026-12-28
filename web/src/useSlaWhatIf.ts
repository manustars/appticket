// The core's answer to what an SLA would have done with the values in its form, asked again as they
// change (SlaWhatIf.tsx).
import { useEffect, useState } from 'react'
import { slaWhatIf, Unauthorized, type SlaContent, type SlaWhatIf } from './api/client'

/** How long after the last change the core is asked. */
const pause = 600

export interface WhatIfAnswer {
  /** The last answer, kept while another is on its way; null until the first, and after a failure. */
  data: SlaWhatIf | null
  /** What went wrong with the values as they are; null otherwise. */
  error: unknown
  /** Whether `data` is not of the values as they are. */
  behind: boolean
  /** Whether the answer on its way was asked for again after a failure. */
  again: boolean
  /** Asks again, after a failure. */
  ask: () => void
}

/**
 * How the SLA `id`, whose latest version is `version`, would have gone with `content`; null for
 * content that is not to be sent, for which nothing is asked. Only the values as they are count: a
 * request for others is given up, and what it would have answered is never shown.
 */
export function useSlaWhatIf(id: string, version: string, content: SlaContent | null, onSignedOut: () => void): WhatIfAnswer {
  const [latest, setLatest] = useState<{ of: string; data: SlaWhatIf | null; error: unknown } | null>(null)
  // As text, so that content written anew that says the same asks nothing.
  const sent = content && JSON.stringify(content)
  // Counted, and for which values, as those typed after it are not asked for again.
  const values = `${id} ${version} ${sent}`
  const [again, setAgain] = useState({ times: 0, of: '' })
  const asked = `${again.times} ${values}`
  useEffect(() => {
    if (sent === null) return
    const request = new AbortController()
    const timer = setTimeout(() => {
      slaWhatIf(id, JSON.parse(sent) as SlaContent, request.signal).then(
        (data) => {
          if (!request.signal.aborted) setLatest({ of: asked, data, error: null })
        },
        (error: unknown) => {
          if (request.signal.aborted) return
          if (error instanceof Unauthorized) onSignedOut()
          else setLatest({ of: asked, data: null, error })
        },
      )
    }, pause)
    return () => {
      clearTimeout(timer)
      request.abort()
    }
  }, [id, sent, asked, onSignedOut])
  const behind = latest?.of !== asked
  return {
    data: latest?.data ?? null, error: behind ? null : latest?.error ?? null, behind,
    again: behind && !latest?.data && again.of === values,
    ask: () => setAgain({ times: again.times + 1, of: values }),
  }
}
