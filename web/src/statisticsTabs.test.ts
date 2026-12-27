// The tabs of the statistics: their addresses, and which one an address opens.
import { describe, expect, it } from 'vitest'
import { shownStatisticsTab, statisticsTabs } from './statisticsTabs'

describe('the tabs of the statistics', () => {
  it('are these, in order, by the words of their addresses', () => {
    expect(statisticsTabs.map(({ id }) => id)).toEqual(['overview', 'sla', 'times', 'customers', 'team'])
  })

  it.each([null, 'overview', 'nowhere', 'Overview'])('the address naming %s opens the overview', (named) => {
    expect(shownStatisticsTab(named).id).toBe('overview')
  })

  it.each(['sla', 'times', 'customers', 'team'])('is the one of its own word: %s', (named) => {
    expect(shownStatisticsTab(named).id).toBe(named)
  })
})
