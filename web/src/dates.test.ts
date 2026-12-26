// How lists say in short when something happened, in English and in Italian.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { dayAt, shortTime } from './dates'

// A browser that names no language, so that each language formats in its default variant (en-GB
// for English) whatever the machine running the tests speaks.
beforeEach(() => {
  vi.stubGlobal('navigator', { languages: [], language: '' })
})
afterEach(() => {
  vi.unstubAllGlobals()
})

/** An instant by the calendar of the machine running the tests, as the browser's is the agent's. */
const local = (year: number, month: number, day: number, hours = 0, minutes = 0) =>
  new Date(year, month - 1, day, hours, minutes).toISOString()

const now = Date.parse(local(2026, 12, 9, 13, 30))

describe('an instant in short', () => {
  it.each([
    ['just after midnight today', local(2026, 12, 9, 0, 5), '00:05', '00:05'],
    ['later today than now', local(2026, 12, 9, 14, 5), '14:05', '14:05'],
    ['a minute before midnight yesterday', local(2026, 12, 8, 23, 59), '8 Dec', '8 dic'],
    ['the first day of this year', local(2026, 1, 1), '1 Jan', '1 gen'],
    ['a minute before this year', local(2025, 12, 31, 23, 59), '31/12/2025', '31/12/25'],
    ['in a year to come', local(2027, 1, 2, 10), '02/01/2027', '02/01/27'],
  ])('%s reads %s and %s', (_, at, en, italian) => {
    expect(shortTime(at, now, 'en')).toBe(en)
    expect(shortTime(at, now, 'it')).toBe(italian)
  })
})

describe('the day it is, for a date field', () => {
  it.each([
    ['at noon', local(2026, 12, 9, 12), '2026-12-09'],
    ['just after midnight', local(2026, 1, 2, 0, 1), '2026-01-02'],
    ['a minute before midnight', local(2026, 12, 31, 23, 59), '2026-12-31'],
  ])('%s is the day of the reader\'s calendar', (_, at, day) => {
    expect(dayAt(Date.parse(at))).toBe(day)
  })
})
