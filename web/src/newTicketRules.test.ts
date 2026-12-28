import { describe, expect, it } from 'vitest'
import { forCustomer, queueShowing, somethingTyped, startOf, type NewTicketFields } from './newTicketRules'
import { allStates, defaultFilters } from './route'

const brightfield = { id: 'c-brightfield', name: 'Brightfield', is_help_desk: false }
const oakmont = { id: 'c-oakmont', name: 'Oakmont', is_help_desk: false }
const customers = [brightfield, oakmont]
const laptop = {
  id: 'a-laptop', name: 'NB-BF-01', kind: 'Laptop', customer_id: brightfield.id, customer_name: 'Brightfield',
  retired_at: null, holder: { address: 'ada@brightfield.test' },
}
const empty: NewTicketFields = {
  customer: '', requester: '', title: '', topic: null, priority: 'normal', note: '', assets: [],
}
const onLaptop: NewTicketFields = {
  ...empty, customer: brightfield.id, requester: 'ada@brightfield.test',
  assets: [{ id: 'a-laptop', name: 'NB-BF-01', kind: 'Laptop' }],
}

describe('what the panel of a new ticket starts from', () => {
  it('nothing given, nothing filled in', () => {
    expect(startOf({ customers, customer: '', asset: null })).toEqual({ fields: empty, refused: null })
  })

  it('a customer', () => {
    expect(startOf({ customers, customer: oakmont.id, asset: null }))
      .toEqual({ fields: { ...empty, customer: oakmont.id }, refused: null })
  })

  it('an asset: its customer, whatever other one is given, the asset and who holds it', () => {
    expect(startOf({ customers, customer: '', asset: laptop })).toEqual({ fields: onLaptop, refused: null })
    expect(startOf({ customers, customer: oakmont.id, asset: laptop })).toEqual({ fields: onLaptop, refused: null })
  })

  it('an asset nobody holds: no requester', () => {
    expect(startOf({ customers, customer: '', asset: { ...laptop, holder: null } }).fields.requester).toBe('')
  })

  it('a customer that gets no tickets, or that the agent does not see, is said and not filled in', () => {
    expect(startOf({ customers, customer: 'c-other', asset: null })).toEqual({ fields: empty, refused: 'customer' })
  })

  it('an asset not found is said, and a customer given with it stays', () => {
    expect(startOf({ customers, customer: '', asset: 'notFound' })).toEqual({ fields: empty, refused: 'asset' })
    expect(startOf({ customers, customer: oakmont.id, asset: 'notFound' }))
      .toEqual({ fields: { ...empty, customer: oakmont.id }, refused: 'asset' })
  })

  it('a retired asset is said, and its customer is filled in alone', () => {
    expect(startOf({ customers, customer: '', asset: { ...laptop, retired_at: '2026-11-02T08:00:00Z' } }))
      .toEqual({ fields: { ...empty, customer: brightfield.id }, refused: 'assetRetired' })
  })

  it('an asset of an offboarded customer is said, and nothing is filled in', () => {
    expect(startOf({ customers: [oakmont], customer: '', asset: laptop }))
      .toEqual({ fields: empty, refused: 'assetOffboarded' })
  })
})

describe('whether the agent typed something in the panel', () => {
  it('not what the link filled in', () => {
    expect(somethingTyped(onLaptop, onLaptop)).toBe(false)
    expect(somethingTyped({ ...onLaptop, assets: [...onLaptop.assets] }, onLaptop)).toBe(false)
  })

  it.each<[string, Partial<NewTicketFields>]>([
    ['the customer', { customer: oakmont.id }],
    ['the requester taken away', { requester: '' }],
    ['the title', { title: 'Does not start' }],
    ['the topic', { topic: 't-hardware' }],
    ['the priority', { priority: 'high' }],
    ['what was said', { note: 'Since this morning' }],
    ['an asset taken away', { assets: [] }],
    ['another asset', { assets: [{ id: 'a-printer', name: 'PRN-BF-01', kind: 'Printer' }] }],
  ])('%s', (_, changed) => {
    expect(somethingTyped({ ...onLaptop, ...changed }, onLaptop)).toBe(true)
  })

  it('not spaces alone, nor what was put back as it was', () => {
    expect(somethingTyped({ ...empty, title: '  ', note: '\n' }, empty)).toBe(false)
  })
})

describe('another customer chosen in the panel', () => {
  it('takes off the assets and the holder of the one before, and names them', () => {
    expect(forCustomer({ ...onLaptop, title: 'Does not start' }, onLaptop, oakmont.id)).toEqual({
      fields: { ...empty, customer: oakmont.id, title: 'Does not start' },
      takenOff: ['NB-BF-01', 'ada@brightfield.test'],
    })
  })

  it('keeps an address the agent typed, which the core checks', () => {
    const typed = { ...onLaptop, requester: 'sam@oakmont.test', assets: [] }
    expect(forCustomer(typed, onLaptop, oakmont.id))
      .toEqual({ fields: { ...typed, customer: oakmont.id }, takenOff: [] })
  })

  it('keeps the holder of an asset when their own customer is chosen again', () => {
    const typed = { ...empty, customer: oakmont.id, requester: 'ada@brightfield.test' }
    expect(forCustomer(typed, onLaptop, brightfield.id))
      .toEqual({ fields: { ...typed, customer: brightfield.id }, takenOff: [] })
  })
})

describe('the filters of the queue once a ticket is opened', () => {
  const opened = { customer: brightfield.id, topic: 't-vpn', assets: ['a-laptop'] }
  const topics = [
    { id: 't-network', names: { en: 'Network' }, children: [{ id: 't-vpn', names: { en: 'VPN' }, children: [] }] },
    { id: 't-hardware', names: { en: 'Hardware' }, children: [] },
  ]

  it('stay where they show it: it is open, and assigned to nobody', () => {
    for (const filters of [
      defaultFilters,
      { ...defaultFilters, assignee: 'none', customer: brightfield.id, topic: 't-vpn', asset: 'a-laptop' },
      { ...defaultFilters, topic: 't-network' },
      { ...defaultFilters, states: allStates },
    ]) expect(queueShowing(filters, opened, topics)).toBe(filters)
  })

  it.each([
    ['tickets of the agent\'s', { assignee: 'me' }],
    ['another customer\'s', { customer: oakmont.id }],
    ['those of another asset', { asset: 'a-printer' }],
    ['those of another topic', { topic: 't-hardware' }],
    ['those at a site, which the ticket may not be at', { site: 's-harbour' }],
    ['those at risk, which it is not yet', { atRisk: true }],
    ['those with some words, which the ticket may not have', { q: 'printer' }],
  ])('drop %s', (_, filter) => {
    expect(queueShowing({ ...defaultFilters, ...filter }, opened, topics)).toEqual(defaultFilters)
  })

  it('drop a topic that is not the ticket\'s own while the topics are not read', () => {
    expect(queueShowing({ ...defaultFilters, topic: 't-network' }, opened, null)).toEqual(defaultFilters)
    const own = { ...defaultFilters, topic: 't-vpn' }
    expect(queueShowing(own, opened, null)).toBe(own)
  })

  it('drop only those: the others stay', () => {
    expect(queueShowing({ ...defaultFilters, assignee: 'me', customer: brightfield.id }, opened, topics))
      .toEqual({ ...defaultFilters, customer: brightfield.id })
  })

  it('with the open ones too, where the queue is of other states', () => {
    expect(queueShowing({ ...defaultFilters, states: ['waiting', 'closed'] }, opened, topics).states)
      .toEqual(['open', 'waiting', 'closed'])
  })
})
