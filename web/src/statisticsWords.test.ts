// What the statistics page says in words, in English and in Italian.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { StatisticsFigure, StatisticsShare } from './api/client'
import type { Catalog } from './i18n/catalog'
import en from './i18n/locales/en.json'
import italian from './i18n/locales/it.json'
import { createI18n } from './i18n/translate'
import { defaultStatisticsFilters, type StatisticsFilters } from './route'
import {
  beingTyped, bucketSlot, changeWords, dayWords, deadlinesChangeWords, filterWords, noneOverTime, overTimeWords, percentWords, periodProblem,
  periodWords, remoteSessionsChangeWords, shareChangeWords, shareWords,
} from './statisticsWords'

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

describe('a share of deadlines met', () => {
  const share = (met: number, of: number, percent: number | null): StatisticsShare => ({ met, of, percent, respected: null })
  const none = share(0, 0, null)

  it.each<[StatisticsShare, string, string, string]>([
    [share(1234, 1300, 94), '94%', '94% (1,234 of 1,300)', '94% (1234 su 1300)'],
    [share(0, 3, 0), '0%', '0% (0 of 3)', '0% (0 su 3)'],
    [share(1, 300, 0), 'less than 1%', 'less than 1% (1 of 300)', 'meno dell\'1% (1 su 300)'],
    [none, '–', 'None ended', 'Nessuna conclusa'],
  ])('%o', (value, percent, inEnglish, translated) => {
    expect(percentWords(value, english)).toBe(percent)
    expect(shareWords(value, english)).toBe(inEnglish)
    expect(shareWords(value, inItalian)).toBe(translated)
  })

  it.each<[string, StatisticsShare, StatisticsShare, string | null, string, string]>([
    ['up', share(9, 10, 90), share(8, 10, 80), '▲', 'Up from 80% in the period before', 'In aumento: 80% nel periodo prima'],
    ['down', share(8, 10, 80), share(9, 10, 90), '▼', 'Down from 90% in the period before', 'In calo: 90% nel periodo prima'],
    ['the same', share(8, 10, 80), share(4, 5, 80), null, 'As in the period before (80%)', 'Come nel periodo prima (80%)'],
    ['up, to one that reads the same', share(909, 1000, 90), share(9, 10, 90), '▲',
      'Up by less than one point from 90% in the period before', 'In aumento di meno di un punto: 90% nel periodo prima'],
    ['down, to one that reads the same', share(9, 10, 90), share(909, 1000, 90), '▼',
      'Down by less than one point from 90% in the period before', 'In calo di meno di un punto: 90% nel periodo prima'],
    ['none before', share(8, 10, 80), none, null, 'None ended in the period before', 'Nessuna conclusa nel periodo prima'],
    ['none now', none, share(4, 5, 80), null, '80% in the period before', '80% nel periodo prima'],
  ])('that changed: %s', (_, now, before, arrow, inEnglish, translated) => {
    expect(shareChangeWords({ ...now, before }, english)).toEqual({ arrow, words: inEnglish })
    expect(shareChangeWords({ ...now, before }, inItalian)).toEqual({ arrow, words: translated })
  })
})

describe('how the deadlines met or missed changed', () => {
  it.each<[string, StatisticsFigure, string | null, string, string]>([
    ['more', { value: 4, before: 3, change_percent: 33 }, '▲',
      '33% more than in the period before (3)', '33% in più del periodo prima (3)'],
    ['from none', { value: 4, before: 0, change_percent: null }, '▲', 'None in the period before', 'Nessuna nel periodo prima'],
    ['none in either', { value: 0, before: 0, change_percent: null }, null,
      'None in the period before either', 'Nessuna nemmeno nel periodo prima'],
    ['no SLA before', { value: 4, before: null, change_percent: null }, null,
      'No comparison: there was no SLA yet when the period before started',
      "Nessun confronto: all'inizio del periodo prima non c'era ancora un SLA"],
  ])('%s', (_, figure, arrow, inEnglish, translated) => {
    expect(deadlinesChangeWords(figure, english)).toEqual({ arrow, words: inEnglish })
    expect(deadlinesChangeWords(figure, inItalian)).toEqual({ arrow, words: translated })
  })
})

describe('how the remote sessions opened changed', () => {
  it.each<[string, StatisticsFigure, string | null, string, string]>([
    ['fewer', { value: 2, before: 3, change_percent: -33 }, '▼',
      '33% fewer than in the period before (3)', '33% in meno del periodo prima (3)'],
    ['from none', { value: 4, before: 0, change_percent: null }, '▲', 'None in the period before', 'Nessuna nel periodo prima'],
    ['none in either', { value: 0, before: 0, change_percent: null }, null,
      'None in the period before either', 'Nessuna nemmeno nel periodo prima'],
  ])('%s', (_, figure, arrow, inEnglish, translated) => {
    expect(remoteSessionsChangeWords(figure, english)).toEqual({ arrow, words: inEnglish })
    expect(remoteSessionsChangeWords(figure, inItalian)).toEqual({ arrow, words: translated })
  })
})

describe('how the share of proposals accepted changed', () => {
  const none = { met: 0, of: 0, percent: null }

  it('has words of its own where none was decided before', () => {
    const change = { met: 2, of: 3, percent: 66, before: none }
    expect(shareChangeWords(change, english, 'statistics.team.noneDecidedBefore').words).toBe('None decided in the period before')
    expect(shareChangeWords(change, inItalian, 'statistics.team.noneDecidedBefore').words).toBe('Nessuna decisa nel periodo prima')
  })
})

describe('the figures over time', () => {
  const counted = { opened: 0, resolved: 0 }
  const whole = { from: '2026-03-02', to: '2026-03-08', whole: true, ...counted }
  const cut = { from: '2026-03-09', to: '2026-03-10', whole: false, ...counted }

  it('say how they are told, and what a cut week or month counts', () => {
    expect(overTimeWords({ bucket_size: 'day', buckets: [whole] }, english)).toBe('By day')
    expect(overTimeWords({ bucket_size: 'week', buckets: [whole] }, english)).toBe('By week, from Monday to Sunday')
    expect(overTimeWords({ bucket_size: 'week', buckets: [whole, cut] }, inItalian))
      .toBe('Per settimana, dal lunedì alla domenica. Una settimana solo in parte nel periodo conta soltanto i giorni che vi rientrano.')
    expect(overTimeWords({ bucket_size: 'month', buckets: [cut, whole] }, english))
      .toBe('By month. A month only partly in the period counts just its days within it.')
  })

  it('say that there are none, but not that none was resolved where that was not recorded', () => {
    const figure = (value: number): StatisticsFigure => ({ value, before: null, change_percent: null })
    const none = { period: { from: '2026-03-02', to: '2026-03-08' }, opened: figure(0), resolved: figure(0) }
    const plainly = 'No ticket was opened or resolved in this period.'
    expect(noneOverTime({ ...none, complete_from: null }, english)).toBe(plainly)
    // Only the period before starts too early.
    expect(noneOverTime({ ...none, complete_from: '2026-03-02' }, english)).toBe(plainly)
    expect(noneOverTime({ ...none, complete_from: '2026-03-03' }, english))
      .toBe('No ticket was opened in this period. Not all the tickets resolved in it were recorded.')
    expect(noneOverTime({ ...none, opened: figure(1), complete_from: null }, english)).toBeUndefined()
    expect(noneOverTime({ ...none, resolved: figure(1), complete_from: null }, english)).toBeUndefined()
  })

  // Whichever commas and spaces Intl of this machine puts in.
  const slot = (...asked: Parameters<typeof bucketSlot>) => {
    const { label, name, note } = bucketSlot(...asked)
    return { label, name: plain(name.replaceAll(',', '')), note }
  }

  it.each([
    ['a day', 'day', '2026-11-29', '2026-11-29', true,
      ['29 Nov', 'Sun 29 Nov 2026', undefined], ['29 nov', 'dom 29 nov 2026', undefined]],
    ['a week', 'week', '2026-11-16', '2026-11-22', true,
      ['16 Nov', '16 – 22 Nov 2026', undefined], ['16 nov', '16 – 22 nov 2026', undefined]],
    ['a week of one day', 'week', '2026-11-29', '2026-11-29', false,
      ['29 Nov', '29 Nov 2026', 'Not the whole week'], ['29 nov', '29 nov 2026', 'Settimana non intera']],
    ['a month', 'month', '2026-11-01', '2026-11-30', true,
      ['Nov 2026', 'November 2026', undefined], ['nov 2026', 'novembre 2026', undefined]],
    // Italian writes the days of a range with two digits, as in the page's head.
    ['a week over two months', 'week', '2026-11-30', '2026-12-06', true,
      ['30 Nov', '30 Nov – 6 Dec 2026', undefined], ['30 nov', '30 nov – 06 dic 2026', undefined]],
    ['a cut month', 'month', '2026-12-11', '2026-12-26', false,
      ['Dec 2026', '11 – 26 Dec 2026', 'Not the whole month'], ['dic 2026', '11 – 26 dic 2026', 'Mese non intero']],
  ] as const)('%s', (_, size, from, to, isWhole, inEnglish, translated) => {
    const as = ([label, name, note]: readonly [string, string, string | undefined]) => ({ label, name, note })
    const bucket = { from, to, whole: isWhole }
    expect(slot(bucket, size, null, english)).toEqual(as(inEnglish))
    expect(slot(bucket, size, null, inItalian)).toEqual(as(translated))
  })

  it('say where the tickets resolved are not all recorded: before the day they are complete from', () => {
    expect(slot(whole, 'week', '2026-03-03', english).note).toBe('Tickets resolved not all recorded')
    expect(slot(whole, 'week', '2026-03-02', english).note).toBeUndefined()
    expect(slot(cut, 'month', '2026-04-01', english).note).toBe('Not the whole month. Tickets resolved not all recorded')
  })

  it('are of the same days for a browser west of Greenwich', () => {
    vi.stubEnv('TZ', 'America/Los_Angeles')
    expect(slot(whole, 'week', null, english)).toEqual({ label: '2 Mar', name: '2 – 8 Mar 2026', note: undefined })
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
