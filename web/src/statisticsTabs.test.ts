// The tabs of the statistics: their addresses, and which one an address opens.
import { describe, expect, it } from 'vitest'
import { lacks, shownStatisticsTab, statisticsTabs } from './statisticsTabs'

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

describe('that a longer period or fewer filters may bring more to count', () => {
  const [none, some] = [{ value: 0, of: 0, tickets: 0 }, { value: 2, of: 2, tickets: 2 }]

  it('is said where a card has nothing of the period', () => {
    expect(lacks.overview({ opened: none })).toBe(true)
    expect(lacks.sla({ default_sla: {}, first_response: none, solution: none })).toBe(true)
    expect(lacks.times({ first_response: some, solution: none })).toBe(true)
    expect(lacks.customers({ customers_with_ticket: none })).toBe(true)
    expect(lacks.team({ proposals: some, remote_sessions: none })).toBe(true)
  })

  it('is not said where each has something', () => {
    expect(lacks.overview({ opened: some })).toBe(false)
    expect(lacks.sla({ default_sla: {}, first_response: none, solution: some })).toBe(false)
    expect(lacks.times({ first_response: some, solution: some })).toBe(false)
    expect(lacks.customers({ customers_with_ticket: some })).toBe(false)
    expect(lacks.team({ proposals: some, remote_sessions: some })).toBe(false)
  })

  it('is not said of deadlines without an SLA, which no period has', () => {
    expect(lacks.sla({ default_sla: null, first_response: none, solution: none })).toBe(false)
  })
})
