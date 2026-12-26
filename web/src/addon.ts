import type { Asset, AssetLiveDetails, AssetWithState, LiveDetails } from './api/client'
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

type Entry = Pick<AssetWithState['state_by_addon'][number], 'state' | 'summary'>

/** What one add-on says of an asset in a line. */
export interface AddonSays {
  /** Null when neither of its answers gives one. */
  state: 'ok' | 'warning' | 'problem' | null
  /** Why, as the add-on wrote it in each language, when it said. */
  summary: Readonly<Record<string, string>> | null
  /** Whether its live details came, are still asked, or did not come. */
  answer: 'given' | 'asked' | 'none'
}

/**
 * What an add-on says of an asset on a ticket: `entry` is its answer in the reads of the states of
 * all its assets, undefined when it gives none, and `details` its live details, undefined while
 * they are asked and null when they did not come. The live details are the later of the two: where
 * their state is another, the summary, which is of the state before, goes.
 */
export function addonSays(entry: Entry | undefined, details: Pick<LiveDetails, 'state'> | null | undefined): AddonSays {
  const known = entry && entry.state !== 'no_answer' ? { state: entry.state, summary: entry.summary ?? null } : null
  if (details && details.state !== known?.state) return { state: details.state, summary: null, answer: 'given' }
  return {
    state: known?.state ?? null,
    summary: known?.summary ?? null,
    answer: details ? 'given' : details === null ? 'none' : 'asked',
  }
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
