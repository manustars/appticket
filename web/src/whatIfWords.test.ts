// What the what-if of the SLA editor says in words, in English and in Italian.
import { describe, expect, it } from 'vitest'
import type { SlaWhatIf, SlaWhatIfShares } from './api/client'
import type { Catalog } from './i18n/catalog'
import en from './i18n/locales/en.json'
import italian from './i18n/locales/it.json'
import { createI18n } from './i18n/translate'
import { anyEnded, asMany, cellWords, changeOf, timeRefused, unlike, whatIfSentence } from './whatIfWords'

const english = createI18n({ locale: 'en', catalog: en as Catalog }, () => {})
const inItalian = createI18n({ locale: 'it', catalog: italian as Catalog }, () => {})

/** So many met of so many, with the whole hundredths the core tells. */
const share = (met: number, of: number) =>
  ({ met, of, percent: of ? Math.floor((met * 100) / of) : null, respected: of ? met / of >= 0.9 : null })
const shares = (was: [number, number], wouldBe: [number, number]): SlaWhatIfShares =>
  ({ was: share(...was), would_be: share(...wouldBe) })
const whatIf = (first: SlaWhatIfShares, solution: SlaWhatIfShares): SlaWhatIf => ({
  period: { from: '2026-03-10', to: '2026-06-07' }, to_respect_percent: 90, first_response: first, solution, by_priority: [],
  by_earlier_versions: 0,
})
const none = shares([0, 0], [0, 0])

describe('the change of a share', () => {
  it.each([
    ['better', shares([8, 10], [9, 10]), '▲', 'Better than it was'],
    ['worse', shares([9, 10], [8, 10]), '▼', 'Worse than it was'],
    ['the same of another number', shares([9, 10], [18, 20]), null, 'No change'],
    ['worse by less than a point', shares([249, 250], [248, 250]), '▼', 'Worse than it was'],
  ])('is %s', (_, given, arrow, words) => {
    const change = changeOf(given)
    expect(change?.arrow).toBe(arrow)
    expect(change && english.t(change.words)).toBe(words)
  })

  it('is not told where either has no deadline', () => {
    expect(changeOf(shares([9, 10], [0, 0]))).toBeNull()
    expect(changeOf(shares([0, 0], [9, 10]))).toBeNull()
  })
})

describe('the deadlines counted', () => {
  it('are some also when only the values typed give any', () => {
    expect(anyEnded(whatIf(none, none))).toBe(false)
    expect(anyEnded(whatIf(none, shares([0, 0], [0, 1])))).toBe(true)
  })

  it('are as many when neither kind has more or fewer', () => {
    expect(asMany(whatIf(shares([1, 2], [2, 2]), none))).toBe(true)
    expect(asMany(whatIf(shares([1, 2], [2, 2]), shares([1, 2], [1, 3])))).toBe(false)
  })
})

describe('the shares of an answer', () => {
  const ofNormal = (first: SlaWhatIfShares, solution: SlaWhatIfShares): SlaWhatIf =>
    ({ ...whatIf(first, solution), by_priority: [{ priority: 'normal', first_response: first, solution }] })

  it('are unlike when those of any priority are, also by the same share of others', () => {
    expect(unlike(ofNormal(shares([1, 2], [1, 2]), none))).toBe(false)
    expect(unlike(ofNormal(none, shares([1, 2], [2, 2])))).toBe(true)
    expect(unlike(ofNormal(shares([1, 2], [2, 4]), none))).toBe(true)
  })
})

describe('the time a draft is refused for', () => {
  it('is named as the form names it', () => {
    expect(timeRefused('times.urgent.solution', english)).toBe('Urgent: Solution within')
    expect(timeRefused('coverage.monday', english)).toBe('')
    expect(timeRefused(null, english)).toBe('')
  })
})

describe('the words for a screen reader', () => {
  const answer = whatIf(shares([9, 10], [8, 10]), shares([1, 2], [0, 0]))

  it('say both shares of each kind', () => {
    expect(whatIfSentence(answer, english)).toBe(
      'First responses in time: 90% (9 of 10), with these values 80% (8 of 10). '
      + 'Solutions in time: 50% (1 of 2), with these values no deadline.')
    expect(whatIfSentence(answer, inItalian)).toContain('Prime risposte nei tempi: 90% (9 su 10), con questi valori 80% (8 su 10).')
  })

  it('say both shares of a priority', () => {
    expect(cellWords(answer.first_response, english)).toBe('as it was: 90%; with these values: 80%')
    expect(cellWords(none, english)).toBe('as it was: no deadline; with these values: no deadline')
  })
})
