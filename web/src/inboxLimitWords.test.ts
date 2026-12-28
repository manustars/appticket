// How much of the inbox time limit a message has left, in words, in English and in Italian.
import { describe, expect, it } from 'vitest'
import type { InboxMessageTimeLimit } from './api/client'
import type { Catalog } from './i18n/catalog'
import en from './i18n/locales/en.json'
import italian from './i18n/locales/it.json'
import { createI18n } from './i18n/translate'
import { inboxLimitLines, inboxStanding, timeLimitWords } from './inboxLimitWords'

const english = createI18n({ locale: 'en', catalog: en as Catalog }, () => {})
const inItalian = createI18n({ locale: 'it', catalog: italian as Catalog }, () => {})

describe('where a message stands', () => {
  it.each<[InboxMessageTimeLimit['state'], number, string, string]>([
    ['in_time', 3600, '1 h left', 'Ancora 1 h'],
    ['in_time', 108_000, '30 h left', 'Ancora 30 h'],
    ['in_time', 3959, '1 h 05 left', 'Ancora 1 h 05'],
    ['near', 899, 'Only 14 min left', 'Manca poco: 14 min'],
    ['near', 60, 'Only 1 min left', 'Manca poco: 1 min'],
    ['in_time', 59, 'Less than 1 min left', 'Ancora meno di 1 min'],
    ['near', 0, 'Only seconds left', 'Manca poco: pochi secondi'],
    ['past', 0, 'Past the limit', 'Limite superato'],
    ['past', -59, 'Past the limit', 'Limite superato'],
    ['past', -660, 'Past the limit by 11 min', 'Limite superato di 11 min'],
    ['past', -7200, 'Past the limit by 2 h', 'Limite superato di 2 h'],
  ])('%s with %i seconds left', (state, seconds_left, inEnglish, translated) => {
    const standing = { due_at: '2026-03-02T10:00:00Z', state, seconds_left }
    expect(timeLimitWords(standing, english.t)).toBe(inEnglish)
    expect(timeLimitWords(standing, inItalian.t)).toBe(translated)
  })
})

describe('how many messages of the inbox are past the limit or near it', () => {
  it.each<[string, number, number, [string, string, string][]]>([
    ['nothing with none of them', 0, 0, []],
    ['one near', 1, 0, [['near', '1 near the limit', '1 vicino al limite']]],
    ['some near', 3, 0, [['near', '3 near the limit', '3 vicini al limite']]],
    ['one past', 0, 1, [['past', '1 past the limit', '1 oltre il limite']]],
    ['those past before those near', 1, 2, [
      ['past', '2 past the limit', '2 oltre il limite'],
      ['near', '1 near the limit', '1 vicino al limite'],
    ]],
  ])('%s', (_, near, past, expected) => {
    const lines = (t: typeof english.t) => inboxLimitLines({ waiting: 7, near, past }, t)
    expect(inboxStanding({ waiting: 7, near, past })).toBe(expected[0]?.[0] ?? null)
    expect(lines(english.t)).toEqual(expected.map(([standing, words]) => ({ standing, words })))
    expect(lines(inItalian.t)).toEqual(expected.map(([standing, , words]) => ({ standing, words })))
  })
})
