// What a ticket's page says of how the ticket came to be, in English and in Italian.
import { describe, expect, it } from 'vitest'
import type { Catalog } from './i18n/catalog'
import en from './i18n/locales/en.json'
import italian from './i18n/locales/it.json'
import { createI18n } from './i18n/translate'
import { originWords } from './origin'

const english = createI18n({ locale: 'en', catalog: en as Catalog }, () => {}).t
const inItalian = createI18n({ locale: 'it', catalog: italian as Catalog }, () => {}).t
const noAddon = { opened_by_addon: null, opened_by_addon_display_name: null }

describe('how a ticket came to be', () => {
  it.each([
    ['mail', 'from\u00a0mail', "da\u00a0un'e-mail"],
    ['portal', 'from\u00a0the\u00a0portal', 'dal\u00a0portale'],
    ['agent', 'by\u00a0an\u00a0agent', 'da\u00a0un\u00a0operatore'],
  ] as const)('is said for one of origin %s, with spaces that do not break the line', (origin, inEnglish, translated) => {
    expect(originWords({ origin, ...noAddon }, english)).toBe(inEnglish)
    expect(originWords({ origin, ...noAddon }, inItalian)).toBe(translated)
  })

  it('names the add-on that opened it, by its display name when it gave one', () => {
    const ticket = { origin: 'addon', opened_by_addon: 'watchtower', opened_by_addon_display_name: null } as const
    expect(originWords(ticket, english)).toBe('by the add-on Watchtower')
    expect(originWords({ ...ticket, opened_by_addon_display_name: 'WatchTower' }, english)).toBe('by the add-on WatchTower')
    expect(originWords(ticket, inItalian)).toBe("dall'add-on Watchtower")
  })
})
