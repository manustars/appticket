// Which language the UI speaks: the agent's own choice if they made one, else the browser's.
import type { Catalog, Key } from './catalog'

/**
 * The languages the UI speaks, each named in itself so that an agent finds their own whatever the
 * UI speaks now. A catalog is loaded only when its language is chosen. To add a language, add its
 * locales/<code>.json and one line here.
 */
export const languages = {
  en: { name: 'English', load: () => import('./locales/en.json') },
  it: { name: 'Italiano', load: () => import('./locales/it.json') },
} satisfies Record<string, { name: string; load: () => Promise<{ default: Catalog }> }>

export type Locale = keyof typeof languages
export const locales = Object.keys(languages) as Locale[]
const fallback: Locale = 'en'

/**
 * What sets the two parts of the UI apart in their language: where the language chosen in this
 * browser is kept, so that the agents' UI and the portal on the same address do not take each
 * other's, and the message that titles the page.
 */
export interface Surface {
  storageKey: string
  title: Key
}

export const agentsUi: Surface = { storageKey: 'hd.locale', title: 'app.title' }

const isLocale = (value: unknown): value is Locale =>
  typeof value === 'string' && Object.hasOwn(languages, value)

const primary = (tag: string) => tag.toLowerCase().split('-')[0]

function browserTags(): readonly string[] {
  return navigator.languages?.length ? navigator.languages : [navigator.language]
}

/** The stored choice; storage can be missing or refuse access (private windows, blocked data). */
function storedLocale(surface: Surface): Locale | null {
  try {
    const value = localStorage.getItem(surface.storageKey)
    return isLocale(value) ? value : null
  } catch {
    return null
  }
}

function storeLocale(surface: Surface, locale: Locale) {
  try {
    localStorage.setItem(surface.storageKey, locale)
  } catch {
    // Not remembered; the choice still holds until the page is reloaded.
  }
}

/** The stored choice, else the browser's language. */
export function initialLocale(surface: Surface): Locale {
  return storedLocale(surface) ?? browserLocale()
}

/** The first of the browser's languages the UI speaks, else English. */
export function browserLocale(): Locale {
  for (const tag of browserTags()) {
    const language = primary(tag)
    if (isLocale(language)) return language
  }
  return fallback
}

/**
 * A text the core gives in each language of the product, such as a topic's name or path, in
 * `locale`; in English where it has none in that language, as in one the product adds later.
 */
export function inLocale(texts: Record<string, string>, locale: Locale): string {
  return texts[locale] ?? texts[fallback]
}

/** A language with its catalog. */
export interface Loaded {
  locale: Locale
  catalog: Catalog
}

/** Fetches a language's catalog; English if that one cannot be had. */
export async function load(locale: Locale): Promise<Loaded> {
  try {
    return { locale, catalog: (await languages[locale].load()).default }
  } catch (error) {
    if (locale === fallback) throw error
    return { locale: fallback, catalog: (await languages[fallback].load()).default }
  }
}

let lastChoice = 0

/** Remembers and loads the language the agent chose; null when a later choice overtook it. */
export async function choose(surface: Surface, locale: Locale): Promise<Loaded | null> {
  const mine = ++lastChoice
  storeLocale(surface, locale)
  const loaded = await load(locale)
  return mine === lastChoice ? loaded : null
}

/**
 * The locale dates and numbers are formatted in: the browser's own tag for the UI's language, so
 * that an agent with en-GB or en-US gets their own dates, else a default variant of the language.
 */
export function formattingLocale(locale: Locale): string {
  return browserTags().find((tag) => primary(tag) === locale) ?? defaultFormatting[locale] ?? locale
}

/**
 * How a language formats dates when the browser does not say which variant the agent uses. Plain
 * "en" would be US style (month first, 12-hour); day first and 24-hour is the likelier reading for
 * an agent whose browser speaks another language.
 */
const defaultFormatting: Partial<Record<Locale, string>> = { en: 'en-GB' }

/** Makes the document say which language it is in, and its title in it. */
export function applyLocale({ locale, catalog }: Loaded, surface: Surface) {
  document.documentElement.lang = locale
  const title = catalog[surface.title]
  if (typeof title === 'string') document.title = title
}
