// The tabs of the statistics: their addresses, and which one an address opens.
import { describe, expect, it } from 'vitest'
import { shownStatisticsTab, statisticsTabs } from './statisticsTabs'

describe('the tabs of the statistics', () => {
  it('are these, in order, by the words of their addresses', () => {
    expect(statisticsTabs.map(({ id }) => id)).toEqual(['overview', 'sla'])
  })

  it.each([null, 'overview', 'nowhere', 'Overview'])('the address naming %s opens the overview', (named) => {
    expect(shownStatisticsTab(named).id).toBe('overview')
  })

  it('is the SLA one by its own word', () => {
    expect(shownStatisticsTab('sla').id).toBe('sla')
  })
})
