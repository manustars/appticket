// Something made of what a page asks for, as a file or a PDF, while the page goes on.
import { useState } from 'react'
import { useAction, type Action } from './useAction'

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
