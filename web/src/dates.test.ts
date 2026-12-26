// How lists say in short when something happened, in English and in Italian.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { dayIn, shortTime } from './dates'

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

describe('the day it is where the help desk is, for a date field', () => {
  it.each([
    ['Europe/Rome', '2026-12-08T23:30:00Z', '2026-12-09'],
    ['America/Los_Angeles', '2026-12-08T23:30:00Z', '2026-12-08'],
    ['America/Los_Angeles', '2026-12-08T07:30:00Z', '2026-12-07'],
    ['Pacific/Auckland', '2026-12-31T12:00:00Z', '2027-01-01'],
  ])('in %s at %s is %s', (timeZone, at, day) => {
    expect(dayIn(timeZone, Date.parse(at))).toBe(day)
  })

  it('is not known in a time zone the browser does not know', () => {
    expect(dayIn('Europe/Atlantis', now)).toBe(undefined)
  })
})
