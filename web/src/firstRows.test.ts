// Which rows of a long list show, and the line under one that is cut on paper, in English and in Italian.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { cutWords, firstRows } from './firstRows'
import type { Catalog } from './i18n/catalog'
import en from './i18n/locales/en.json'
import italian from './i18n/locales/it.json'
import { createI18n } from './i18n/translate'

const english = createI18n({ locale: 'en', catalog: en as Catalog }, () => {})
const inItalian = createI18n({ locale: 'it', catalog: italian as Catalog }, () => {})

// A browser that names no language, so that each formats in its default variant (en-GB for English).
beforeEach(() => {
  vi.stubGlobal('navigator', { languages: [], language: '' })
})
afterEach(() => {
  vi.unstubAllGlobals()
})

const letters = [...'abcdefghijkl']

describe('the rows of a list that show', () => {
  it('are the first ten, in their order, until the page opens the others', () => {
    expect(firstRows(letters, { open: false, onPaper: false }).join('')).toBe('abcdefghij')
    expect(firstRows(letters, { open: true, onPaper: false })).toEqual(letters)
  })

  it('are the first ten on paper, whatever is open', () => {
    expect(firstRows(letters, { open: false, onPaper: true }).join('')).toBe('abcdefghij')
    expect(firstRows(letters, { open: true, onPaper: true }).join('')).toBe('abcdefghij')
  })

  it('are all of them where there are ten or fewer', () => {
    expect(firstRows(letters.slice(0, 10), { open: false, onPaper: true }).join('')).toBe('abcdefghij')
    expect(firstRows(['a'], { open: false, onPaper: true })).toEqual(['a'])
    expect(firstRows([], { open: false, onPaper: true })).toEqual([])
  })
})

describe('the line under a list on paper', () => {
  const list = { shown: 10, of: 214, ofTickets: false, inReport: false }

  it('says how many rows are printed and how many there are', () => {
    expect(cutWords(list, english)).toBe('10 of 214')
    expect(cutWords({ ...list, of: 12_345 }, english)).toBe('10 of 12,345')
    expect(cutWords(list, inItalian)).toBe('10 su 214')
    expect(cutWords({ ...list, of: 12_345 }, inItalian)).toBe('10 su 12.345')
  })

  it('is not there where nothing is left out', () => {
    expect(cutWords({ ...list, of: 10, ofTickets: true }, english)).toBeNull()
    expect(cutWords({ ...list, shown: 0, of: 0 }, english)).toBeNull()
  })

  it('says which tickets are in the CSV export under a list of tickets', () => {
    expect(cutWords({ ...list, ofTickets: true }, english))
      .toBe('10 of 214. The tickets opened in the period are all in the CSV export.')
    expect(cutWords({ ...list, ofTickets: true }, inItalian))
      .toBe('10 su 214. I nuovi ticket del periodo sono tutti nel file CSV.')
  })

  it('names the CSV file of the report in a report for a customer, under a list of tickets alone', () => {
    expect(cutWords({ ...list, ofTickets: true, inReport: true }, english))
      .toBe('10 of 214. The tickets opened in the period are all in the CSV file of this report.')
    expect(cutWords({ ...list, ofTickets: true, inReport: true }, inItalian))
      .toBe('10 su 214. I nuovi ticket del periodo sono tutti nel file CSV di questo resoconto.')
    expect(cutWords({ ...list, inReport: true }, english)).toBe('10 of 214')
  })
})
