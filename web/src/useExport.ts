// Something made of what a page asks for, as a file or a PDF, while the page goes on.
import { useEffect, useRef, useState } from 'react'
import { useAction, type Action } from './useAction'

/** Tells, of what was begun while the page asked for `asked`, whether the page is there and still asks for it. */
export function useStillAsked(asked: string): () => boolean {
  const now = useRef<string | null>(asked)
  useEffect(() => {
    now.current = asked
    return () => { now.current = null }
  }, [asked])
  return () => now.current === asked
}

/**
 * `asked`: what the page asks for now. A failure is told whatever the page shows when it comes, and goes once
 * the agent then asks for something else; another tab asks for the same.
 */
export function useExport(asked: string, onSignedOut: () => void): Pick<Action, 'busy' | 'error' | 'run'> {
  const { busy, error, run } = useAction(onSignedOut)
  const [failure, setFailure] = useState<{ error: unknown; asked: string } | null>(null)
  if (error !== (failure?.error ?? null)) setFailure(error === null ? null : { error, asked })
  return { busy, error: failure?.asked === asked ? failure.error : null, run }
}
