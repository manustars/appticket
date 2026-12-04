// The live details of an asset: what its source and the add-ons linked to it say of it now, asked
// by the core when the page asks, beside the asset. They come after the assets themselves, and an
// add-on that did not answer in time shows them as unavailable; nothing else on the page waits.
// An add-on that offers remote access says so there too, and agents whose role allows it open it.
import { useState } from 'react'
import { openRemoteAccess, type AssetLiveDetails, type RemoteAccessView } from './api/client'
import { addonName, inLanguage } from './addon'
import { useI18n } from './i18n/context'
import { Problem } from './Problem'
import { useSession } from './session'
import { useAction } from './useAction'

type Offered = NonNullable<NonNullable<AssetLiveDetails['details']>['remote_access']>

/**
 * The live details of one asset, from each add-on asked. `asking` names the add-ons being asked
 * (its source, then those linked to it) while the answer has not come yet. Remote access opened
 * here is opened from `ticketNumber` when given, and `onOpened` follows it.
 */
export function LiveDetails({ details, asking = [], ticketNumber, onOpened, onSignedOut }: {
  details: AssetLiveDetails[] | undefined
  asking?: readonly string[]
  ticketNumber?: number
  onOpened?: () => void
  onSignedOut: () => void
}) {
  const { t, locale } = useI18n()
  const { can } = useSession()
  if (!details) {
    if (asking.length === 0) return null
    return (
      <div className="live-details muted">
        {asking.map((addon) => <div key={addon}>{t('liveDetails.asking', { addon: addonName(addon) })}</div>)}
      </div>
    )
  }
  if (details.length === 0) return null
  return (
    <div className="live-details">
      {details.map((d) => {
        const addon = addonName(d.addon)
        if (!d.details) {
          return (
            <div key={d.addon} className="live">
              <span className="marker unavailable">{t('liveDetails.unavailable', { addon })}</span>
            </div>
          )
        }
        const { state, fields, links, remote_access: offered } = d.details
        return (
          <div key={d.addon} className="live">
            <span className={`marker live-${state}`}>
              {addon}: {t(`liveDetails.${state}`)}
            </span>
            {fields.map((f, i) => (
              <span key={i} className="live-field">
                <span className="muted">{inLanguage(f.label, locale)}:</span> {f.value}
              </span>
            ))}
            {links.map((l, i) => (
              <a key={i} href={l.url} target="_blank" rel="noopener noreferrer">{inLanguage(l.label, locale)}</a>
            ))}
            {offered && can('assets.remote_control') && (
              <RemoteAccess assetId={d.asset_id} addon={d.addon} offered={offered} ticketNumber={ticketNumber}
                onOpened={onOpened} onSignedOut={onSignedOut} />
            )}
          </div>
        )
      })}
    </div>
  )
}

/** The views an add-on opens on an asset, disabled while the device is offline. */
function RemoteAccess({ assetId, addon, offered, ticketNumber, onOpened, onSignedOut }: {
  assetId: string
  addon: string
  offered: Offered
  ticketNumber?: number
  onOpened?: () => void
  onSignedOut: () => void
}) {
  const { t } = useI18n()
  const action = useAction(onSignedOut)
  const [blocked, setBlocked] = useState(false)

  function open(view: RemoteAccessView) {
    // The window is opened at the click itself, which browsers allow, and sent to the link once
    // the core answers. The link is shown nowhere and kept nowhere.
    const opened = window.open('', '_blank')
    setBlocked(!opened)
    if (!opened) return
    // What the link opens must not reach back into the help desk's window.
    opened.opener = null
    opened.document.title = t('remoteAccess.opening')
    opened.document.body.textContent = t('remoteAccess.opening')
    void action.run(async () => {
      try {
        const link = await openRemoteAccess(assetId, addon, view, ticketNumber ?? null)
        opened.location.replace(link.url)
      } catch (refused) {
        opened.close()
        throw refused
      }
    }).then((ok) => {
      if (ok) onOpened?.()
    })
  }

  return (
    <div className="remote-access">
      <span className="muted">{t('remoteAccess.label')}</span>
      {offered.views.map((view) => (
        <button key={view} type="button" className="link" disabled={!offered.online || action.busy}
          onClick={() => open(view)}>
          {t(`remoteAccess.${view}`)}
        </button>
      ))}
      {!offered.online && <span className="marker unavailable">{t('remoteAccess.offline')}</span>}
      {blocked && <p className="error" role="alert">{t('remoteAccess.blocked')}</p>}
      <Problem error={action.error} />
    </div>
  )
}
