// The groups of the asset list: which one each asset is in, in what order and how many, and which
// the table shows when a count box is pressed.
import { describe, expect, it } from 'vitest'
import type { AssetWithState } from './api/client'
import { groupAssets, groupsShown } from './assetGroups'

/** An asset as the grouping reads it: its name and its asset state. */
const asset = (name: string, state: AssetWithState['state'], more: Partial<AssetWithState> = {}) =>
  ({ name, state, ...more }) as AssetWithState

const names = (assets: AssetWithState[]) => assets.map((a) => a.name)

describe('the groups of the asset list', () => {
  it('put each asset with those in its state, in the order the core gave them', () => {
    const groups = groupAssets([
      asset('LAPTOP-01', 'ok'), asset('PRINTER-01', 'warning'), asset('SRV-01', 'problem'),
      asset('SRV-02', 'no_answer'), asset('SRV-03', 'problem'),
    ])
    expect(names(groups.problem)).toEqual(['SRV-01', 'SRV-03'])
    expect(names(groups.warning)).toEqual(['PRINTER-01'])
    expect(names(groups.no_answer)).toEqual(['SRV-02'])
    expect(names(groups.fine)).toEqual(['LAPTOP-01'])
  })

  it('keep the assets that no add-on gives a state, as those retired, with the fine ones', () => {
    const groups = groupAssets([
      asset('LAPTOP-01', 'ok'), asset('LAPTOP-02', null), asset('LAPTOP-03', undefined),
      asset('LAPTOP-04', null, { retired_at: '2026-01-07T09:00:00Z' }),
    ])
    expect(names(groups.fine)).toEqual(['LAPTOP-01', 'LAPTOP-02', 'LAPTOP-03', 'LAPTOP-04'])
    expect([groups.problem, groups.warning, groups.no_answer]).toEqual([[], [], []])
  })
})

describe('the table of the asset list', () => {
  const groups = groupAssets([
    asset('LAPTOP-01', 'ok'), asset('SRV-02', 'no_answer'), asset('SRV-01', 'problem'),
  ])

  it('shows the groups that have assets, the worst first', () => {
    expect(groupsShown(groups, '')).toEqual(['problem', 'no_answer', 'fine'])
  })

  it('shows the group picked alone, and none when that has no assets', () => {
    expect(groupsShown(groups, 'no_answer')).toEqual(['no_answer'])
    expect(groupsShown(groups, 'warning')).toEqual([])
  })
})
