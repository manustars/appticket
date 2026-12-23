import { useState } from 'react'
import { notFromOwnPages } from './api/client'

/**
 * Signing out, of the help desk or of the portal: `signOut` asks the core, which says where the
 * browser goes for the identity provider to end its session too, if anywhere; `onLeft` follows
 * when it goes nowhere. `refused` when the core did not take the request, the person still being
 * signed in.
 */
export function useSignOut(signOut: () => Promise<string | null>, onLeft: () => void) {
  const [refused, setRefused] = useState(false)

  async function leave() {
    setRefused(false)
    try {
      const atProvider = await signOut()
      // The provider ends its session too, then sends the browser back to the sign-in page.
      if (atProvider) window.location.assign(atProvider)
      else onLeft()
    } catch (error) {
      // Still signed in: the sign-in page would say otherwise.
      if (notFromOwnPages(error)) setRefused(true)
      // The session may be gone already: the sign-in page follows all the same.
      else onLeft()
    }
  }

  return { leave, refused }
}
