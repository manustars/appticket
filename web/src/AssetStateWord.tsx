// An asset's state in a word, in the asset list and on a ticket's assets.
import type { AssetWithState } from './api/client'
import { useI18n } from './i18n/context'
import { addonsOf } from './remoteViews'
import { AssetStateMark } from './StateMark'

/**
 * The asset state in a word beside its shape; the date of a retired asset, whose add-ons are not
 * asked; that it has no add-ons, or no state from them. `named` says "Asset state" before it to
 * screen readers, where no column header names it.
 */
export function AssetStateWord({ asset: a, named = false }: { asset: AssetWithState; named?: boolean }) {
  const { t, formatTime } = useI18n()
  if (a.retired_at) return <span className="marker retired">{t('assets.retired', { date: formatTime(a.retired_at) })}</span>
  if (!a.state) {
    return <span className="muted">{addonsOf(a).length === 0 ? t('assetList.noAddons') : t('asset.noState')}</span>
  }
  return (
    <AssetStateMark state={a.state}>
      {named && <span className="visually-hidden">{t('asset.stateLabel')} </span>}
      {t(`assetState.${a.state}`)}
    </AssetStateMark>
  )
}
