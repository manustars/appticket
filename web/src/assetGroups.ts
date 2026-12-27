// The groups of the asset list, one per asset state, which its count boxes count and its table shows
// one after the other.
import type { AssetWithState } from './api/client'

/**
 * The groups of the asset list, worst first: the asset states, the last one also holding the assets
 * without one, as those no add-on supplies or is linked to.
 */
export const assetGroups = ['problem', 'warning', 'no_answer', 'fine'] as const
export type AssetGroup = (typeof assetGroups)[number]

export type GroupedAssets = Record<AssetGroup, AssetWithState[]>

/** The group an asset is in: its asset state, with the assets without one among the fine. */
const groupOf = (a: AssetWithState): AssetGroup =>
  a.state === 'problem' || a.state === 'warning' || a.state === 'no_answer' ? a.state : 'fine'

/**
 * The assets in their groups, each in the core's order (by name). The count boxes and the groups
 * of the table both count these, so that they always agree.
 */
export function groupAssets(assets: AssetWithState[]): GroupedAssets {
  const groups: GroupedAssets = { problem: [], warning: [], no_answer: [], fine: [] }
  for (const a of assets) groups[groupOf(a)].push(a)
  return groups
}

/** The groups the table shows, worst first: those that have assets, or the one `picked` if it has. */
export const groupsShown = (groups: GroupedAssets, picked: AssetGroup | ''): AssetGroup[] =>
  assetGroups.filter((group) => (!picked || picked === group) && groups[group].length > 0)
