// Remote access as an add-on offers it in its live details (ADR 0014): the views it opens on an
// asset, for the agents whose role allows it, and what stopped the last opening.
import type { AssetLiveDetails, RemoteAccessView } from './api/client'
import { useI18n } from './i18n/context'
import { Problem } from './Problem'
import { useRemoteAccess, type RemoteAccessOpener } from './useRemoteAccess'

type Offered = NonNullable<NonNullable<AssetLiveDetails['details']>['remote_access']>

/** Why the last opening failed: the browser's blocked window, or the refusal. */
export function RemoteAccessProblem({ opener }: { opener: RemoteAccessOpener }) {
  const { t } = useI18n()
  return (
    <>
      {opener.blocked && <p className="error" role="alert">{t('remoteAccess.blocked')}</p>}
      <Problem error={opener.error} />
    </>
  )
}

/**
 * The views an add-on opens on an asset, disabled while the device is offline. `onOpened` follows
 * a view that opened; `onAttempted` follows every attempt, opened or refused, since the help desk
 * records both.
 */
export function RemoteAccess({ assetId, addon, offered, ticketNumber, onOpened, onAttempted, onSignedOut }: {
  assetId: string
  addon: string
  offered: Offered
  ticketNumber?: number
  onOpened?: () => void
  onAttempted?: () => void
  onSignedOut: () => void
}) {
  const { t } = useI18n()
  const opener = useRemoteAccess(onSignedOut)

  function open(view: RemoteAccessView) {
    void opener.open(assetId, addon, view, ticketNumber).then((ok) => {
      if (ok) onOpened?.()
    }).finally(() => onAttempted?.())
  }

  return (
    <div className="remote-access">
      <span className="muted">{t('remoteAccess.label')}</span>
      {offered.views.map((view) => (
        <button key={view} type="button" className="link" disabled={!offered.online || opener.busy}
          onClick={() => open(view)}>
          {t(`remoteAccess.${view}`)}
        </button>
      ))}
      {!offered.online && <span className="marker unavailable">{t('remoteAccess.offline')}</span>}
      <RemoteAccessProblem opener={opener} />
    </div>
  )
}
