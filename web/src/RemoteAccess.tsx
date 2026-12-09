// Remote access (ADR 0014): the views an add-on opens on an asset, as it offers them in its live
// details, for the agents whose role allows it; Desktop, Terminal and Files at the head of an asset,
// on its page and on a ticket; and what stopped the last opening.
import { useEffect, useId, useRef, useState } from 'react'
import type { AssetLiveDetails, RemoteAccessView } from './api/client'
import { addonName } from './addon'
import { useI18n } from './i18n/context'
import { Problem } from './Problem'
import type { Offer, ViewOffers } from './remoteViews'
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

/**
 * Desktop, Terminal and Files at the head of an asset: a button opens the view through the one
 * add-on that offers it; when several do, it opens a small menu naming them, so that the agent can
 * fall back on another when one does not work.
 */
export function HeadRemoteAccess({ assetId, offers, opener }: {
  assetId: string
  offers: ViewOffers[]
  opener: RemoteAccessOpener
}) {
  const { t } = useI18n()
  const offline = offers.every((v) => v.offers.every((o) => !o.online))
  return (
    <div className="head-remote-access" role="group" aria-label={t('asset.remoteAccess')}>
      {offers.map(({ view, offers: through }) => through.length === 1 ? (
        <button key={view} type="button" disabled={!through[0].online || opener.busy}
          onClick={() => void opener.open(assetId, through[0].addon, view)}>
          {t(`remoteAccess.${view}`)}
        </button>
      ) : (
        <ViewMenu key={view} view={view} offers={through} busy={opener.busy}
          onChoose={(addon) => void opener.open(assetId, addon, view)} />
      ))}
      {offline && <span className="marker unavailable">{t('remoteAccess.offline')}</span>}
    </div>
  )
}

/**
 * A view several add-ons offer: its button shows the add-ons to open it through. It closes on a
 * choice and on Escape, the focus going back to its button, on a click elsewhere and when the focus
 * leaves it.
 */
function ViewMenu({ view, offers, busy, onChoose }: {
  view: RemoteAccessView
  offers: Offer[]
  busy: boolean
  onChoose: (addon: string) => void
}) {
  const { t } = useI18n()
  const [open, setOpen] = useState(false)
  const wrapper = useRef<HTMLDivElement>(null)
  const button = useRef<HTMLButtonElement>(null)
  const id = useId()

  useEffect(() => {
    if (!open) return
    const outside = (e: MouseEvent) => {
      if (!wrapper.current?.contains(e.target as Node)) setOpen(false)
    }
    const escape = (e: KeyboardEvent) => {
      if (e.key !== 'Escape') return
      setOpen(false)
      button.current?.focus()
    }
    document.addEventListener('mousedown', outside)
    document.addEventListener('keydown', escape)
    return () => {
      document.removeEventListener('mousedown', outside)
      document.removeEventListener('keydown', escape)
    }
  }, [open])

  return (
    <div className="view-menu" ref={wrapper}
      onBlur={(e) => {
        // A click on an item that cannot be chosen (through an add-on that cannot reach the asset)
        // moves the focus nowhere, and the menu stays; a click elsewhere closes it above.
        const next = e.relatedTarget
        if (next && !wrapper.current?.contains(next)) setOpen(false)
      }}>
      <button ref={button} type="button" aria-expanded={open} aria-controls={open ? id : undefined}
        aria-label={t('asset.viewThrough', { view: t(`remoteAccess.${view}`) })}
        onClick={() => setOpen(!open)}>
        {t(`remoteAccess.${view}`)} <span aria-hidden="true">▾</span>
      </button>
      {open && (
        <ul id={id} className="view-menu-list">
          {offers.map((o) => (
            <li key={o.addon}>
              <button type="button" disabled={!o.online || busy}
                onClick={() => { setOpen(false); button.current?.focus(); onChoose(o.addon) }}>
                {t('asset.through', { addon: addonName(o.addon, o.displayName) })}
                {!o.online && <span className="muted"> · {t('remoteAccess.offline')}</span>}
              </button>
            </li>
          ))}
        </ul>
      )}
    </div>
  )
}
