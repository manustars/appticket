// What the statistics page says in words, in English and in Italian.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { StatisticsFigure } from './api/client'
import type { Catalog } from './i18n/catalog'
import en from './i18n/locales/en.json'
import italian from './i18n/locales/it.json'
import { createI18n } from './i18n/translate'
import { defaultStatisticsFilters, type StatisticsFilters } from './route'
import { beingTyped, changeWords, dayWords, filterWords, periodProblem, periodWords } from './statisticsWords'

const english = createI18n({ locale: 'en', catalog: en as Catalog }, () => {})
const inItalian = createI18n({ locale: 'it', catalog: italian as Catalog }, () => {})

// A browser that names no language, so that each formats in its default variant (en-GB for English).
beforeEach(() => {
  vi.stubGlobal('navigator', { languages: [], language: '' })
})
afterEach(() => {
  vi.unstubAllGlobals()
  vi.unstubAllEnvs()
})

/** With one plain space on each side of the dash, whichever Intl of this machine puts there, if any. */
const plain = (text: string) => text.replace(/\s*–\s*/, ' – ')

describe('a period', () => {
  it.each([
    ['within a year', '2026-11-27', '2026-12-26', '27 Nov – 26 Dec 2026', '27 nov – 26 dic 2026'],
    ['over two years', '2025-12-30', '2026-01-12', '30 Dec 2025 – 12 Jan 2026', '30 dic 2025 – 12 gen 2026'],
    ['of one day', '2026-03-02', '2026-03-02', '2 Mar 2026', '2 mar 2026'],
  ])('%s', (_, from, to, inEnglish, translated) => {
    expect(plain(periodWords({ from, to }, 'en'))).toBe(inEnglish)
    expect(plain(periodWords({ from, to }, 'it'))).toBe(translated)
  })

  it.each(['America/Los_Angeles', 'Pacific/Auckland'])('is of the same days for a browser in %s', (zone) => {
    vi.stubEnv('TZ', zone)
    expect(dayWords('2026-03-02', 'en')).toBe('2 Mar 2026')
    expect(plain(periodWords({ from: '2026-03-01', to: '2026-03-02' }, 'en'))).toBe('1 – 2 Mar 2026')
  })
})

describe('the filters in force', () => {
  const names = { customer: 'Brightfield', topic: 'Account › Unlock' }
  it.each<[string, Partial<StatisticsFilters>, string, string]>([
    ['none', {}, 'no filters', 'senza filtri'],
    ['one', { priority: 'high' }, 'priority High', 'priorità Alta'],
    ['all of them', { customer: 'c1', topic: 't1', priority: 'urgent', origin: 'addon' },
      'customer Brightfield, topic Account › Unlock, priority Urgent, origin Add-on',
      'cliente Brightfield, argomento Account › Unlock, priorità Urgente, origine Add-on'],
  ])('%s', (_, change, inEnglish, translated) => {
    const filters = { ...defaultStatisticsFilters, ...change }
    expect(filterWords(filters, names, english)).toBe(inEnglish)
    expect(filterWords(filters, names, inItalian)).toBe(translated)
  })

  it('a name not known yet is left open, not left out', () => {
    expect(filterWords({ ...defaultStatisticsFilters, customer: 'c1' }, { customer: null, topic: null }, english)).toBe('customer …')
  })
})

describe('how a figure changed', () => {
  it.each<[string, StatisticsFigure, string | null, string, string]>([
    ['more', { value: 4, before: 3, change_percent: 33 }, '▲',
      '33% more than in the period before (3)', '33% in più del periodo prima (3)'],
    ['fewer', { value: 0, before: 4, change_percent: -100 }, '▼',
      '100% fewer than in the period before (4)', '100% in meno del periodo prima (4)'],
    ['by less than one in a hundred', { value: 1001, before: 1000, change_percent: 0 }, '▲',
      'less than 1% more than in the period before (1,000)', 'meno dell\'1% in più del periodo prima (1000)'],
    ['the same', { value: 4, before: 4, change_percent: 0 }, null,
      'As in the period before (4)', 'Come nel periodo prima (4)'],
    ['from none', { value: 4, before: 0, change_percent: null }, '▲',
      'None in the period before', 'Nessuno nel periodo prima'],
    ['none in either', { value: 0, before: 0, change_percent: null }, null,
      'None in the period before either', 'Nessuno nemmeno nel periodo prima'],
    ['nothing to compare with', { value: 4, before: null, change_percent: null }, null,
      'No comparison: the period before is not complete', 'Nessun confronto: il periodo prima non è completo'],
  ])('%s', (_, figure, arrow, inEnglish, translated) => {
    expect(changeWords(figure, english)).toEqual({ arrow, words: inEnglish })
    expect(changeWords(figure, inItalian)).toEqual({ arrow, words: translated })
  })
})

describe('a day of a date field', () => {
  it.each([
    ['', true], ['0002-03-02', true], ['0020-03-02', true], ['0202-03-02', true],
    ['2026-03-02', false], ['1999-12-31', false],
  ])('%s: still being typed is %s', (day, typing) => {
    expect(beingTyped(day)).toBe(typing)
  })
})

describe('two days that make no period', () => {
  it.each([
    ['one day', '2026-03-02', '2026-03-02', null],
    ['three years', '2023-03-02', '2026-03-01', null],
    ['a day more', '2023-03-02', '2026-03-02', 'length'],
    ['three years from a 29 February', '2024-02-29', '2027-02-28', null],
    ['the last before the first', '2026-03-02', '2026-03-01', 'order'],
    ['a year being typed', '0202-03-02', '2026-03-01', 'years'],
    ['too far ahead', '2999-12-31', '3000-01-01', 'years'],
  ])('%s', (_, from, to, problem) => {
    expect(periodProblem({ from, to })).toBe(problem)
  })
})
