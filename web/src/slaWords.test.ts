// What an SLA says, in words, in English and in Italian.
import { describe, expect, it } from 'vitest'
import type { DayOfCoverage, SlaContent, SlaPriorityTimes, SlaTime } from './api/client'
import type { Catalog } from './i18n/catalog'
import en from './i18n/locales/en.json'
import italian from './i18n/locales/it.json'
import { createI18n } from './i18n/translate'
import { closedDates, closedDaysWords, coverageHoursWords, coverageWords, customerSlaWords, timesWords } from './slaWords'

const english = createI18n({ locale: 'en', catalog: en as Catalog }, () => {})
const inItalian = createI18n({ locale: 'it', catalog: italian as Catalog }, () => {})

const nothing: SlaPriorityTimes = { first_response: null, solution: null, at_all_hours: false }
const office = ['08:30', '18:00'] as const
const week = ['monday', 'tuesday', 'wednesday', 'thursday', 'friday', 'saturday', 'sunday'] as const

/** The same hours on each of `days`. */
const on = (days: readonly DayOfCoverage['day'][], [opens, closes]: readonly [string, string]): DayOfCoverage[] =>
  days.map((day) => ({ day, opens, closes }))

const says = (content: Partial<Omit<SlaContent, 'times'>> & { times?: Partial<SlaContent['times']> }): SlaContent => ({
  coverage: [], national_holidays_closed: false, closed_days: [], ...content,
  times: { low: nothing, normal: nothing, high: nothing, urgent: nothing, ...content.times },
})

const time = (amount: number, unit: SlaTime['unit']): SlaTime => ({ amount, unit })

describe('the coverage', () => {
  it.each<[string, DayOfCoverage[], string, string]>([
    ['days that follow one another', on(week.slice(0, 5), office),
      'Monday to Friday from 08:30 to 18:00', 'da lunedì a venerdì dalle 08:30 alle 18:00'],
    ['a day with hours of its own', [...on(week.slice(0, 5), office), ...on(['saturday'], ['09:00', '13:00'])],
      'Monday to Friday from 08:30 to 18:00; Saturday from 09:00 to 13:00',
      'da lunedì a venerdì dalle 08:30 alle 18:00; sabato dalle 09:00 alle 13:00'],
    ['a day in the middle with hours of its own',
      [...on(['monday', 'tuesday'], office), ...on(['wednesday'], ['08:30', '13:00']), ...on(['thursday', 'friday'], office)],
      'Monday, Tuesday, Thursday, and Friday from 08:30 to 18:00; Wednesday from 08:30 to 13:00',
      'lunedì, martedì, giovedì e venerdì dalle 08:30 alle 18:00; mercoledì dalle 08:30 alle 13:00'],
    ['two days', on(['monday', 'tuesday'], office),
      'Monday and Tuesday from 08:30 to 18:00', 'lunedì e martedì dalle 08:30 alle 18:00'],
    ['days apart', on(['monday', 'wednesday', 'friday'], office),
      'Monday, Wednesday, and Friday from 08:30 to 18:00', 'lunedì, mercoledì e venerdì dalle 08:30 alle 18:00'],
    ['a run of days and one apart', on(['monday', 'tuesday', 'wednesday', 'friday'], office),
      'Monday to Wednesday and Friday from 08:30 to 18:00', 'da lunedì a mercoledì e venerdì dalle 08:30 alle 18:00'],
    ['every day', on(week, office), 'every day from 08:30 to 18:00', 'ogni giorno dalle 08:30 alle 18:00'],
    ['hours up to midnight', on(['friday'], ['14:00', '00:00']),
      'Friday from 14:00 to midnight', 'venerdì dalle 14:00 a mezzanotte'],
    ['whole days', on(week, ['00:00', '00:00']), 'every day, the whole day', 'ogni giorno, tutto il giorno'],
    ['no day', [], 'no hours on any day', 'nessuna ora in nessun giorno'],
  ])('%s', (_, coverage, inEnglish, translated) => {
    expect(coverageWords(says({ coverage }), english)).toBe(inEnglish)
    expect(coverageWords(says({ coverage }), inItalian)).toBe(translated)
  })

  it('names the priorities that count at all hours, the most urgent first', () => {
    const onCall = { ...nothing, solution: time(4, 'hours'), at_all_hours: true }
    const content = says({ coverage: on(week.slice(0, 5), office), times: { high: onCall, urgent: onCall } })
    expect(coverageWords(content, english)).toBe('Monday to Friday from 08:30 to 18:00; Urgent and High at all hours of every day')
    expect(coverageWords(content, inItalian)).toBe('da lunedì a venerdì dalle 08:30 alle 18:00; Urgente e Alta a tutte le ore di ogni giorno')
    // Not where nothing has a priority.
    expect(coverageHoursWords(content, english)).toBe('Monday to Friday from 08:30 to 18:00')
    expect(coverageHoursWords(says({ times: { urgent: onCall } }), inItalian)).toBe('nessuna ora in nessun giorno')
  })

  it('does not say it of a priority without a time, which counts nothing', () => {
    const content = says({ coverage: on(['monday'], office), times: { urgent: { ...nothing, at_all_hours: true } } })
    expect(coverageWords(content, english)).toBe('Monday from 08:30 to 18:00')
  })

  it('without hours, is only what counts at all hours', () => {
    const content = says({ times: { urgent: { ...nothing, solution: time(4, 'hours'), at_all_hours: true } } })
    expect(coverageWords(content, english)).toBe('Urgent at all hours of every day')
    expect(coverageWords(content, inItalian)).toBe('Urgente a tutte le ore di ogni giorno')
  })
})

describe('the closed days', () => {
  it.each<[boolean, string[], string, string]>([
    [false, [], 'none', 'nessuno'],
    [true, [], 'national holidays', 'festività nazionali'],
    [false, ['2027-06-29'], '1 day', '1 giorno'],
    [true, ['2027-06-29'], 'national holidays and 1 other day', 'festività nazionali e 1 altro giorno'],
    [true, ['2027-06-29', '2027-12-24'], 'national holidays and 2 other days', 'festività nazionali e altri 2 giorni'],
  ])('holidays closed: %s, others: %j', (national_holidays_closed, closed_days, inEnglish, translated) => {
    expect(closedDaysWords(says({ national_holidays_closed, closed_days }), english)).toBe(inEnglish)
    expect(closedDaysWords(says({ national_holidays_closed, closed_days }), inItalian)).toBe(translated)
  })

  it('are listed as dates, each the day it is wherever it is read', () => {
    expect(closedDates(says({ closed_days: ['2027-06-29', '2027-12-24'] }), 'it')).toBe('29 giu 2027, 24 dic 2027')
  })
})

describe('the times', () => {
  it('are said by priority, the most urgent first, with the unit in the singular or the plural', () => {
    const content = says({ times: {
      urgent: { ...nothing, first_response: time(30, 'minutes'), solution: time(1, 'hours') },
      high: { ...nothing, first_response: time(1, 'minutes'), solution: time(8, 'hours') },
      normal: { ...nothing, first_response: time(1, 'working_days'), solution: time(3, 'working_days') },
    } })
    expect(timesWords(content, english)).toEqual([
      { priority: 'urgent', words: 'first response in 30 minutes, solution in 1 hour' },
      { priority: 'high', words: 'first response in 1 minute, solution in 8 hours' },
      { priority: 'normal', words: 'first response in 1 working day, solution in 3 working days' },
      { priority: 'low', words: 'no times' },
    ])
    expect(timesWords(content, inItalian)).toEqual([
      { priority: 'urgent', words: 'prima risposta in 30 minuti, soluzione in 1 ora' },
      { priority: 'high', words: 'prima risposta in 1 minuto, soluzione in 8 ore' },
      { priority: 'normal', words: 'prima risposta in 1 giorno lavorativo, soluzione in 3 giorni lavorativi' },
      { priority: 'low', words: 'nessun tempo' },
    ])
  })

  it('say which of the two is missing', () => {
    const content = says({ times: {
      urgent: { ...nothing, first_response: time(30, 'minutes') },
      high: { ...nothing, solution: time(8, 'hours') },
    } })
    const words = (i18n: typeof english) => timesWords(content, i18n).slice(0, 2).map((line) => line.words)
    expect(words(english)).toEqual([
      'first response in 30 minutes, no solution time', 'solution in 8 hours, no first response time'])
    expect(words(inItalian)).toEqual([
      'prima risposta in 30 minuti, nessun tempo di soluzione', 'soluzione in 8 ore, nessun tempo di prima risposta'])
  })
})

describe('the SLA of a customer', () => {
  it.each([
    ['default', 'Standard', 'Standard, the default', 'Standard, predefinito'],
    ['default', null, 'No SLA yet', 'Ancora nessuno SLA'],
    ['named', 'Premium', 'Premium', 'Premium'],
    ['none', null, 'No SLA', 'Nessuno SLA'],
  ] as const)('%s, %s', (choice, name, inEnglish, translated) => {
    expect(customerSlaWords({ choice, name }, english.t)).toBe(inEnglish)
    expect(customerSlaWords({ choice, name }, inItalian.t)).toBe(translated)
  })
})
