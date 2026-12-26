// What the open ticket's conversation holds and in which order, and what it says of a change, in
// English and in Italian.
import { describe, expect, it } from 'vitest'
import type { TicketChange, TimelineEntry } from './api/client'
import type { Catalog } from './i18n/catalog'
import en from './i18n/locales/en.json'
import italian from './i18n/locales/it.json'
import { createI18n } from './i18n/translate'
import { changeWords, conversationOf, writtenByRequester } from './conversationItems'

const english = createI18n({ locale: 'en', catalog: en as Catalog }, () => {}).t
const inItalian = createI18n({ locale: 'it', catalog: italian as Catalog }, () => {}).t

const nora = { kind: 'agent', agent: { id: 'a1', name: 'Nora' } } as const
const note = (id: string, at: string): TimelineEntry => ({
  kind: 'note', id, author_name: 'Nora', body: 'Checked.', by_addon: false, created_at: at,
})
const state = (at: string, old: 'open' | 'waiting', now: 'open' | 'waiting' | 'resolved'): TicketChange => ({
  at, made_by: nora, change: { kind: 'state', old, new: now },
})
const oakmont = { id: 'c2', name: 'Oakmont' }

/** What stands where, as an entry's id or a change's instant. */
const order = (timeline: TimelineEntry[], history: TicketChange[]) =>
  conversationOf(timeline, history).map((item) => (item.kind === 'change' ? item.change.at : item.entry.id))

describe('the conversation of a ticket', () => {
  it('has each change in its place among what was written, the history being newest first', () => {
    const timeline = [note('first', '2026-12-01T09:00:00Z'), note('second', '2026-12-01T11:00:00Z')]
    const history = [state('2026-12-01T12:00:00Z', 'waiting', 'resolved'), state('2026-12-01T10:00:00Z', 'open', 'waiting')]
    expect(order(timeline, history)).toEqual(['first', '2026-12-01T10:00:00Z', 'second', '2026-12-01T12:00:00Z'])
  })

  it('puts a change after the message that made it at the same instant', () => {
    const at = '2026-12-01T09:00:00.25Z'
    // The same instant, though the two are written with other fractions of a second.
    expect(order([note('reply', '2026-12-01T09:00:00.250Z')], [state(at, 'open', 'waiting')])).toEqual(['reply', at])
  })

  it('tells apart instants within one millisecond', () => {
    const change = '2026-12-01T09:00:00.123456Z'
    expect(order([note('later', '2026-12-01T09:00:00.123457Z')], [state(change, 'open', 'waiting')]))
      .toEqual([change, 'later'])
  })

  it('leaves out the changes that are not of state or of customer', () => {
    const history: TicketChange[] = [
      { at: '2026-12-01T10:00:00Z', made_by: nora, change: { kind: 'priority', old: 'low', new: 'high' } },
      { at: '2026-12-01T09:00:00Z', made_by: nora, change: { kind: 'customer', old: null, new: oakmont } },
    ]
    expect(order([], history)).toEqual(['2026-12-01T09:00:00Z'])
  })
})

describe('a change, in one line', () => {
  it('says the state the ticket went to', () => {
    const change = { kind: 'state', old: 'open', new: 'waiting' } as const
    expect(changeWords(change, english)).toBe('State changed to Waiting')
    expect(changeWords(change, inItalian)).toBe('Nuovo stato: In attesa')
  })

  it('says the customer the ticket moved to, or that the agent has no access to it', () => {
    expect(changeWords({ kind: 'customer', old: null, new: oakmont }, english)).toBe('Moved to Oakmont')
    expect(changeWords({ kind: 'customer', old: oakmont, new: null }, english)).toBe('Moved to a customer outside your customer access')
    expect(changeWords({ kind: 'customer', old: oakmont, new: null }, inItalian)).toBe('Spostato a un cliente fuori dal tuo accesso ai clienti')
  })
})

describe('the writer of a received message', () => {
  const requester = { addresses: ['ines@example.com', 'ines.b@example.com'] }
  it('is the requester when it came from one of their addresses, however capitalized', () => {
    expect(writtenByRequester('Ines.B@Example.com', requester)).toBe(true)
  })
  it('is not the requester from another address, or on a ticket without one', () => {
    expect(writtenByRequester('tom@example.com', requester)).toBe(false)
    expect(writtenByRequester('ines@example.com', null)).toBe(false)
  })
})
