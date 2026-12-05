// Opening remote access (ADR 0014): a view of an asset through an add-on that offers it, from the
// asset's page, beside a customer's assets or on a ticket.
import { useState } from 'react'
import { openRemoteAccess, type RemoteAccessView } from './api/client'
import { useI18n } from './i18n/context'
import { useAction } from './useAction'

/** Opening a view of an asset through an add-on, and what stopped it, if anything. */
export interface RemoteAccessOpener {
  /**
   * Opens `view` of the asset through `addon`, from `ticketNumber` when given; called in the
   * click itself. Whether the link came.
   */
  open: (assetId: string, addon: string, view: RemoteAccessView, ticketNumber?: number) => Promise<boolean>
  busy: boolean
  /** The browser refused the new window. */
  blocked: boolean
  /** The core's refusal, or the add-on's. */
  error: unknown
}

export function useRemoteAccess(onSignedOut: () => void): RemoteAccessOpener {
  const { t } = useI18n()
  const action = useAction(onSignedOut)
  const [blocked, setBlocked] = useState(false)

  function open(assetId: string, addon: string, view: RemoteAccessView, ticketNumber?: number) {
    // The window is opened at the click itself, which browsers allow, and sent to the link once
    // the core answers. The link is shown nowhere and kept nowhere.
    const opened = window.open('', '_blank')
    setBlocked(!opened)
    if (!opened) return Promise.resolve(false)
    // What the link opens must not reach back into the help desk's window.
    opened.opener = null
    opened.document.title = t('remoteAccess.opening')
    opened.document.body.textContent = t('remoteAccess.opening')
    return action.run(async () => {
      try {
        const link = await openRemoteAccess(assetId, addon, view, ticketNumber ?? null)
        opened.location.replace(link.url)
      } catch (refused) {
        opened.close()
        throw refused
      }
    })
  }

  return { open, busy: action.busy, blocked, error: action.error }
}
