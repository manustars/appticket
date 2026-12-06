import type { AssetLiveDetails, AssetWithState } from './api/client'
import type { Loaded } from './useAction'

/** An add-on's name as a name: `assistant` reads as "Assistant". */
export const addonName = (name: string) => name.charAt(0).toUpperCase() + name.slice(1)

/**
 * What an add-on wrote per language (a proposal's rationale, a label of live details) in the
 * agent's language: that language, else English, else the first one the add-on gave, else
 * nothing. It is shown as the add-on wrote it, never translated here.
 */
export function inLanguage(texts: Readonly<Record<string, string>>, locale: string): string | null {
  const given = (language: string) => texts[language]?.trim() || null
  return given(locale) ?? given('en') ?? Object.keys(texts).map(given).find((r) => r !== null) ?? null
}

/**
 * Why an asset has a problem or a warning: the entry of the first of its add-ons, its source then
 * those linked to it, that gives it that state in their reads of all their assets; null for any
 * other asset state.
 */
export function whyOf(a: AssetWithState): AssetWithState['state_by_addon'][number] | null {
  const state = a.state
  if (state !== 'problem' && state !== 'warning') return null
  return a.state_by_addon.find((e) => e.state === state) ?? null
}

/**
 * What `addon` says of an asset now, from the read of the asset's live details: undefined while
 * it is asked, null when it did not say or the read failed.
 */
export function detailsFrom(
  live: Loaded<AssetLiveDetails[] | null>,
  addon: string,
): AssetLiveDetails['details'] | undefined {
  if (!live.data) return live.error ? null : undefined
  return live.data.find((d) => d.addon === addon)?.details ?? null
}
