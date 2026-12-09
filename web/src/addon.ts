import type { Asset, AssetLiveDetails, AssetWithState } from './api/client'
import type { Loaded } from './useAction'

/**
 * An add-on as agents read it, wherever it is named: the name of its system it gave the core, as
 * it is written ("MeshCentral"), else its registered name with a capital letter (`assistant` reads
 * as "Assistant"). Every place that names an add-on goes through it, with the display name the API
 * gives beside the name.
 */
export const addonName = (name: string, displayName: string | null | undefined) =>
  displayName?.trim() || name.charAt(0).toUpperCase() + name.slice(1)

/** The display name `addon`, the asset's source or one linked to it, gave; null for none. */
export function displayNameOn(
  a: Pick<Asset, 'source_addon' | 'source_addon_display_name' | 'linked_addons'>,
  addon: string,
): string | null {
  if (addon === a.source_addon) return a.source_addon_display_name ?? null
  return a.linked_addons.find((l) => l.addon === addon)?.addon_display_name ?? null
}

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
 * The add-on's word on an asset that a ticket shows beside it: why it has a problem or a warning,
 * or, for an ok one, the first of its add-ons that says something of it in a summary; null for an
 * asset without an answer, without add-ons or retired, which have no state from them.
 */
export function summaryOf(a: AssetWithState): AssetWithState['state_by_addon'][number] | null {
  if (a.state === 'ok') {
    const says = (e: AssetWithState['state_by_addon'][number]) =>
      e.state === 'ok' && Object.values(e.summary ?? {}).some((text) => text.trim())
    return a.state_by_addon.find(says) ?? null
  }
  return whyOf(a)
}

/**
 * What `addon` says of an asset now, from a read of the asset's live details (its own, or the
 * ticket's narrowed to it): undefined while it is asked, null when it did not say or the read failed.
 */
export function detailsFrom(
  live: Pick<Loaded<AssetLiveDetails[] | null>, 'data' | 'error'>,
  addon: string,
): AssetLiveDetails['details'] | undefined {
  if (!live.data) return live.error ? null : undefined
  return live.data.find((d) => d.addon === addon)?.details ?? null
}
