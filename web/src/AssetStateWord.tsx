// An asset's state in a word, and what one add-on says of it, in the asset list, on the asset's page
// and on a ticket's assets.
import type { AssetWithState } from './api/client'
import { inLanguage } from './addon'
import { useI18n } from './i18n/context'
import { addonsOf } from './remoteViews'
import { AssetStateMark } from './StateMark'
import { Tag } from './Tag'

/**
 * The asset state in a word beside its shape; the date of a retired asset, whose add-ons are not
 * asked; that it has no add-ons, or no state from them. `named` says "Asset state" before it to
 * screen readers, where no column header names it.
 */
export function AssetStateWord({ asset: a, named = false }: { asset: AssetWithState; named?: boolean }) {
  const { t, formatTime } = useI18n()
  if (a.retired_at) return <Tag tone="ended">{t('assets.retired', { date: formatTime(a.retired_at) })}</Tag>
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

/**
 * What came of the read of the states of all of an add-on's assets for one of them: its state and
 * why, that the add-on did not answer in time, or, without an entry, that it gives no state.
 */
export function AddonAnswer({ entry }: { entry: AssetWithState['state_by_addon'][number] | undefined }) {
  const { t } = useI18n()
  if (!entry) return <span className="muted">{t('assetList.addonNoState')}</span>
  if (entry.state === 'no_answer') return <AssetStateMark state="no_answer">{t('assetList.addonNoAnswer')}</AssetStateMark>
  return <AddonSaying state={entry.state} summary={entry.summary} />
}

/**
 * What an add-on says of an asset: its state's shape, then its summary, or the state's word when it
 * gives none; to screen readers the word before a summary too.
 */
export function AddonSaying({ state, summary }: {
  state: 'ok' | 'warning' | 'problem'
  /** As the add-on wrote it in each language. */
  summary: Readonly<Record<string, string>> | null | undefined
}) {
  const { t, locale } = useI18n()
  const words = summary && inLanguage(summary, locale)
  return (
    <span className={`asset-state addon-says state-${state}`}>
      {words && <span className="visually-hidden">{t(`assetState.${state}`)}: </span>}
      {words || t(`assetState.${state}`)}
    </span>
  )
}
