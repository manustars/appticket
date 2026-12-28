// What a waiting ticket waits for, in words for agents and for requesters.
import { afterAll, beforeAll, expect, it, vi } from 'vitest'
import type { Catalog } from './i18n/catalog'
import english from './i18n/locales/en.json'
import italian from './i18n/locales/it.json'
import { createI18n } from './i18n/translate'
import { portalWaitingWords, waitingWords, type WaitsFor } from './waitingWords'

const en = createI18n({ locale: 'en', catalog: english }, () => {})
const itWords = createI18n({ locale: 'it', catalog: italian as Catalog }, () => {})
// A browser that names no language, so that dates read the same on any machine.
beforeAll(() => {
  vi.stubGlobal('navigator', { languages: [], language: '' })
})
afterAll(() => {
  vi.unstubAllGlobals()
})

const customer: WaitsFor = { waiting_reason: 'customer', agreed_date: null }
const supplier: WaitsFor = { waiting_reason: 'third_party', agreed_date: null }
const agreed: WaitsFor = { waiting_reason: 'agreed_intervention', agreed_date: '2026-12-14' }

it.each([
  [customer, 'Waiting for the customer', 'In attesa del cliente'],
  [supplier, 'Waiting for a supplier or another third party', 'In attesa di un fornitore o di un altro terzo'],
  [agreed, 'Intervention agreed for Mon, 14 Dec 2026', 'Intervento concordato per lun 14 dic 2026'],
])('says to agents %o', (ticket, inEnglish, inItalian) => {
  expect(waitingWords(ticket, en)).toBe(inEnglish)
  expect(waitingWords(ticket, itWords)).toBe(inItalian)
})

it.each([
  ['today', 'Intervention agreed for today, Mon, 14 Dec 2026', 'Intervento concordato per oggi, lun 14 dic 2026'],
  ['passed', 'Agreed date passed: Mon, 14 Dec 2026', 'Data concordata passata: lun 14 dic 2026'],
  [null, 'Intervention agreed for Mon, 14 Dec 2026', 'Intervento concordato per lun 14 dic 2026'],
] as const)('says to agents how the day agreed stands, as the core says it: %s', (agreed_date_reached, inEnglish, inItalian) => {
  expect(waitingWords({ ...agreed, agreed_date_reached }, en)).toBe(inEnglish)
  expect(waitingWords({ ...agreed, agreed_date_reached }, itWords)).toBe(inItalian)
})

it('says to requesters the day agreed alone, also if told that it has passed', () => {
  const passed = { ...agreed, agreed_date_reached: 'passed' as const }
  expect(portalWaitingWords(passed, en)).toBe('Intervention agreed for Mon, 14 Dec 2026')
})

it.each([
  [customer, 'Waiting for an answer from your side', 'In attesa di una risposta da parte tua'],
  [supplier, 'Waiting for a supplier or another third party', 'In attesa di un fornitore o di un altro terzo'],
  [agreed, 'Intervention agreed for Mon, 14 Dec 2026', 'Intervento concordato per lun 14 dic 2026'],
])('says to requesters %o', (ticket, inEnglish, inItalian) => {
  expect(portalWaitingWords(ticket, en)).toBe(inEnglish)
  expect(portalWaitingWords(ticket, itWords)).toBe(inItalian)
})

it('says nothing of a ticket that does not wait', () => {
  const open: WaitsFor = { waiting_reason: null, agreed_date: null }
  expect([waitingWords(open, en), portalWaitingWords(open, en)]).toEqual([null, null])
})
