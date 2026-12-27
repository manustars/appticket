// How long tickets take, in words, in English and in Italian.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { SlaContent, StatisticsTimeFigure } from './api/client'
import {
  bandSlot, countedHoursWords, durationWords, fewWords, hoursWords, leftOutWords, noTimeWords, partWords, solutionsLeftOutWords,
  timeChangeWords,
} from './durationWords'
import type { Catalog } from './i18n/catalog'
import en from './i18n/locales/en.json'
import italian from './i18n/locales/it.json'
import { createI18n } from './i18n/translate'

const english = createI18n({ locale: 'en', catalog: en as Catalog }, () => {})
const inItalian = createI18n({ locale: 'it', catalog: italian as Catalog }, () => {})

beforeEach(() => {
  vi.stubGlobal('navigator', { languages: [], language: '' })
})
afterEach(() => {
  vi.unstubAllGlobals()
})

const MINUTE = 60
const HOUR = 60 * MINUTE
/** A day of 9 hours and a half. */
const DAY = 9.5 * HOUR

describe('a duration', () => {
  it.each([
    [0, 'less than 1 min', 'meno di 1 min'],
    [59, 'less than 1 min', 'meno di 1 min'],
    [45 * MINUTE + 59, '45 min', '45 min'],
    [HOUR + 5 * MINUTE, '1 h 05', '1 h 05'],
    [2 * DAY - 1, '18 h 59', '18 h 59'],
    [2 * DAY, '2 days', '2 giorni'],
    [4.5 * DAY, '4.5 days', '4,5 giorni'],
  ])('of %d seconds is told in hours, and from two days on in days', (seconds, inEnglish, translated) => {
    expect(durationWords(seconds, DAY, english)).toBe(inEnglish)
    expect(durationWords(seconds, DAY, inItalian)).toBe(translated)
  })

  it('is told in hours where a day is worth nothing, and by a dash where there is none', () => {
    expect(durationWords(50 * HOUR, null, english)).toBe('50 h')
    expect(durationWords(null, DAY, english)).toBe('–')
  })

  it('says the hours of its days where they are not those of the page', () => {
    expect(durationWords(5.3 * 24 * HOUR, 24 * HOUR, english, DAY)).toBe('5.3 days of 24 h')
    expect(durationWords(5.3 * 24 * HOUR, 24 * HOUR, inItalian, DAY)).toBe('5,3 giorni da 24 h')
    expect(durationWords(30 * HOUR, 24 * HOUR, english, DAY)).toBe('30 h')
  })

  it('is told in whole hours when they are many', () => {
    expect(hoursWords(99 * HOUR + 30 * MINUTE, english)).toBe('99 h 30')
    expect(hoursWords(2111 * HOUR + 40 * MINUTE, english)).toBe('2,112 h')
  })
})

describe('a time of a few tickets', () => {
  it.each([
    [0, undefined], [1, 'Of 1 ticket only'], [4, 'Of 4 tickets only'], [5, undefined],
  ])('over %d says how many it counts under 5', (tickets, words) => {
    expect(fewWords({ tickets }, english)).toBe(words)
  })
})

describe('the change of a time', () => {
  const time = (seconds: number | null, tickets = 9) => ({
    tickets: seconds === null ? 0 : tickets, median_seconds: seconds, nine_in_ten_seconds: null, day_seconds: DAY,
    left_out: { before_history: 0, without_hours: 0 },
  })
  const change = (now: number | null, before: StatisticsTimeFigure['before'], i18n = english) =>
    timeChangeWords({ ...time(now), before }, 'median_seconds', DAY, i18n)

  it('says which way it went and what it was', () => {
    expect(change(HOUR, time(2 * HOUR))).toEqual({ arrow: '▼', words: 'Shorter than in the period before (2 h)' })
    expect(change(3 * HOUR, time(2 * HOUR))).toEqual({ arrow: '▲', words: 'Longer than in the period before (2 h)' })
    expect(change(3 * HOUR, time(2 * HOUR), inItalian))
      .toEqual({ arrow: '▲', words: 'Più lunga che nel periodo prima (2 h)' })
  })

  it('says how many tickets the period before had when they were few', () => {
    expect(change(HOUR, time(2 * HOUR, 3)).words).toBe('Shorter than in the period before (2 h, of 3 tickets)')
  })

  it('is none between two that read the same', () => {
    expect(change(HOUR + 20, time(HOUR + 40))).toEqual({ arrow: null, words: 'As in the period before (1 h)' })
  })

  it('says what there is nothing to compare with', () => {
    expect(change(HOUR, null).words).toBe('No comparison: the period before is not complete')
    expect(change(HOUR, time(null)).words).toBe('None in the period before')
    expect(change(null, time(null)).words).toBe('None in the period before either')
    const untold = { ...time(null), left_out: { before_history: 2, without_hours: 0 } }
    expect(change(HOUR, untold).words).toBe('No time that can be counted in the period before')
    expect(change(null, time(HOUR)).words).toBe('1 h in the period before')
  })
})

describe('a band of duration', () => {
  it.each([
    [0, 15 * MINUTE, '≤ 15 min', 'Up to 15 min'],
    [0, HOUR, '≤ 1 h', 'Up to 1 h'],
    [30 * MINUTE, HOUR, '30–60 min', 'Over 30 min, up to 1 h'],
    [HOUR, 4 * HOUR, '1–4 h', 'Over 1 h, up to 4 h'],
    [8 * HOUR, null, '> 8 h', 'Over 8 h'],
  ])('from %d to %s is named in short and in full', (from_seconds, to_seconds, label, name) => {
    expect(bandSlot({ from_seconds, to_seconds }, english)).toMatchObject({ label, name })
  })
})

it('a band is on two lines with its unit under it', () => {
  expect(bandSlot({ from_seconds: 30 * MINUTE, to_seconds: HOUR }, english).stacked).toEqual(['30–60', 'min'])
})

describe('the tickets without a time', () => {
  const figure = (tickets: number, before_history = 0, without_hours = 0) =>
    ({ tickets, left_out: { before_history, without_hours } })

  it('are none only where none is left out', () => {
    expect(noTimeWords([figure(0)], 'None.', english)).toBe('None.')
    expect(noTimeWords([figure(0), figure(0, 0, 1)], 'None.', english)).toBe('No time that can be counted in this period.')
    expect(noTimeWords([figure(0, 3), figure(1)], 'None.', english)).toBeUndefined()
  })

  it('are said with why they are left out', () => {
    expect(leftOutWords(figure(1), figure(1), english)).toEqual([])
    expect(leftOutWords(figure(1, 2), figure(0, 3), english)).toEqual([
      'The times of tickets opened before the help desk recorded changes of state are left out. '
      + 'In this period: 2 for the first response, 3 for the solution.',
    ])
    expect(leftOutWords(figure(1, 1), figure(1, 0, 4), inItalian)).toHaveLength(2)
  })
})

it('the solutions without a time are said by why they have none', () => {
  expect(solutionsLeftOutWords({ before_history: 0, without_hours: 0 }, english)).toEqual([])
  expect(solutionsLeftOutWords({ before_history: 1200, without_hours: 0 }, english)).toEqual([
    'The times of tickets opened before the help desk recorded changes of state are left out: 1,200 of those resolved in this period.',
  ])
  expect(solutionsLeftOutWords({ before_history: 1, without_hours: 2 }, inItalian)).toHaveLength(2)
})

it('a part of the time says its share and its hours', () => {
  expect(partWords({ spent: 'worked_on', seconds: 8.5 * HOUR, percent: 51 }, english)).toBe('51% (8 h 30)')
  expect(partWords({ spent: 'customer', seconds: 30, percent: 0 }, english)).toBe('less than 1% (less than 1 min)')
  expect(partWords({ spent: 'customer', seconds: 0, percent: 0 }, english)).toBe('0% (0 h)')
})

describe('the hours counted', () => {
  const content: SlaContent = {
    coverage: (['monday', 'tuesday', 'wednesday'] as const).map((day) => ({ day, opens: '08:30', closes: '18:00' })),
    national_holidays_closed: true, closed_days: [], times: {},
  }
  const sla = { name: 'Standard', content }

  it('are said with the default SLA and what a day is worth', () => {
    expect(countedHoursWords({ counted: 'sla', default_sla: sla, day_seconds: DAY }, english)).toBe(
      'Times count in the hours of each ticket\'s SLA, those of the default SLA for a ticket without one. The default is '
      + 'Standard: Monday to Wednesday from 08:30 to 18:00. Closed days: national holidays. A day is worth 9 h 30, '
      + 'the longest of the default SLA; where every ticket counts at all hours, the days are said to be of 24 h.')
  })

  it('are the clock\'s when they are chosen, and while there is no SLA', () => {
    const day = { counted: 'clock', day_seconds: 24 * HOUR } as const
    expect(countedHoursWords({ ...day, default_sla: sla }, english)).toMatch(/^Times count by the clock.* worth 24 h\. Deadlines/)
    expect(countedHoursWords({ ...day, default_sla: null }, inItalian)).toMatch(/^L'help desk non ha ancora uno SLA.* vale 24 h\.$/)
  })

  it('make no day where the default SLA has none', () => {
    const none = { name: 'On call', content: { ...content, coverage: [] } }
    expect(countedHoursWords({ counted: 'sla', default_sla: none, day_seconds: null }, english)).not.toMatch(/worth/)
  })
})
