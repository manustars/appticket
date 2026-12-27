import { afterAll, beforeAll, describe, expect, it, vi } from 'vitest'
import { dueWords, lateWords } from './deadlineWords'
import type { Catalog } from './i18n/catalog'
import english from './i18n/locales/en.json'
import italian from './i18n/locales/it.json'
import { createI18n } from './i18n/translate'

const en = createI18n({ locale: 'en', catalog: english }, () => {})
const itWords = createI18n({ locale: 'it', catalog: italian as Catalog }, () => {})
// A browser that names no language, so that each language formats in its default variant, whatever
// machine the tests run on.
beforeAll(() => {
  vi.stubGlobal('navigator', { languages: [], language: '' })
})
afterAll(() => {
  vi.unstubAllGlobals()
})

/** By the calendar of the machine the tests run on, as the reader's browser does. */
const local = (...at: [number, number, number, number, number]) => new Date(...at).toISOString()

describe('when a deadline is due', () => {
  const now = new Date(2026, 11, 27, 10, 0).getTime()
  it('says the time alone only of today', () => {
    expect(dueWords(local(2026, 11, 27, 14, 5), now, en)).toBe('today, 14:05')
    expect(dueWords(local(2026, 11, 27, 14, 5), now, itWords)).toBe('oggi, 14:05')
  })
  it('says the day and the time of another day, before or after', () => {
    expect(dueWords(local(2026, 11, 28, 9, 0), now, en)).toBe('28 Dec, 09:00')
    expect(dueWords(local(2026, 11, 25, 9, 0), now, itWords)).toBe('25 dic, 09:00')
  })
  it('says yesterday with its time, as the bench calls it', () => {
    expect(dueWords(local(2026, 11, 26, 9, 0), now, en)).toBe('yesterday, 09:00')
    expect(dueWords(local(2026, 11, 26, 9, 0), now, itWords)).toBe('ieri, 09:00')
  })
  it('says the year when it is not this one', () => {
    expect(dueWords(local(2027, 0, 4, 9, 0), now, en)).toBe('04/01/2027, 09:00')
  })
})

describe('by how much a deadline was late', () => {
  it('is told in hours, however long', () => {
    expect(lateWords({ late_seconds: 34920 }, en)).toBe('9 h 42')
    expect(lateWords({ late_seconds: 30 }, en)).toBe('less than 1 min')
  })
  it('says when no hour of the SLA went by, and when they cannot be counted', () => {
    expect(lateWords({ late_seconds: 0 }, en)).toBe("only outside the SLA's hours")
    expect(lateWords({ late_seconds: null }, itWords)).toBe('non si può contare')
  })
})
