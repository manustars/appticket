// The names of what the statistics are filtered on, on the page and on paper.
import { describe, expect, it } from 'vitest'
import type { CustomerSummary, StatisticsAgent, Topic } from './api/client'
import { GivenUp } from './everyTab'
import { agentsTurnedOnSince, filterNames, namesKnown, readFilterLists } from './filterNames'
import { defaultStatisticsFilters } from './route'

const pia = { id: 'a1', name: 'Pia Marsh' } as StatisticsAgent
const brightfield = { id: 'c1', name: 'Brightfield' } as CustomerSummary
const none = { customer: null, topic: null, agent: null }
const filteredOn = (change: Partial<typeof defaultStatisticsFilters>) => ({ ...defaultStatisticsFilters, ...change })

describe('the names of the filters', () => {
  it('are those of the lists, or that there is none, and not known without a list', () => {
    const lists = { customers: [brightfield], topics: null, agents: [pia] }
    expect(filterNames(filteredOn({ customer: 'c1', agent: 'a2' }), lists, 'en', 'not found'))
      .toEqual({ customer: 'Brightfield', topic: null, agent: 'not found' })
  })

  it('are known where none is needed', () => {
    expect(namesKnown(filteredOn({ priority: 'high' }), none)).toBe(true)
  })

  it.each(['customer', 'topic', 'agent'] as const)('are not while that of the %s is not', (filter) => {
    const filters = filteredOn({ [filter]: 'x' })
    expect(namesKnown(filters, none)).toBe(false)
    expect(namesKnown(filters, { ...none, [filter]: 'Brightfield' })).toBe(true)
  })
})

describe('reading the names for paper', () => {
  const always = () => true
  const read = {
    customers: async () => [brightfield],
    topics: async (): Promise<Topic[]> => { throw new Error('asked for') },
    agents: async () => [pia],
  }

  it('asks for the lists of the filters in force, and for no other', async () => {
    expect(await readFilterLists(filteredOn({ customer: 'c1', agent: 'a1' }), read, always))
      .toEqual({ customers: [brightfield], topics: null, agents: [pia] })
  })

  it('fails when one cannot be read', async () => {
    await expect(readFilterLists(filteredOn({ topic: 't1' }), read, always)).rejects.toThrow('asked for')
  })

  it('stops once the page asks for something else, also when what it asked for fails', async () => {
    const filters = filteredOn({ customer: 'c1', topic: 't1' })
    await expect(readFilterLists(filters, read, () => false)).rejects.toBeInstanceOf(GivenUp)
    await expect(readFilterLists(filteredOn({ topic: 't1' }), read, () => false)).rejects.toBeInstanceOf(GivenUp)
  })

  it('tells a list read while figures per agent were off, which has not even the agent who asks', () => {
    const lists = { customers: null, topics: null }
    expect(agentsTurnedOnSince({ ...lists, agents: [] })).toBe(true)
    expect(agentsTurnedOnSince({ ...lists, agents: [pia] })).toBe(false)
    expect(agentsTurnedOnSince({ ...lists, agents: null })).toBe(false)
  })
})
