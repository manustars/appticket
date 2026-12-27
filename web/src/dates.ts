// The days and the instants of the agents' screens: how an instant reads in short where many stand
// together, as when each ticket of a list was updated or each message of the inbox came, its exact
// date and time one press away (ShortInstant in Instant.tsx); and which day it is where the help
// desk is, for a date field.
import { formattingLocale, type Locale } from './i18n/locale'

/**
 * The day it is at `now` in `timeZone`, wherever the browser is, as a date field writes it;
 * undefined for a time zone the browser does not know.
 */
export function dayIn(timeZone: string, now: number): string | undefined {
  try {
    const parts = new Intl.DateTimeFormat('en', {
      timeZone, calendar: 'gregory', numberingSystem: 'latn', year: 'numeric', month: '2-digit', day: '2-digit',
    }).formatToParts(now)
    const part = (type: 'year' | 'month' | 'day') => parts.find((p) => p.type === type)?.value
    return `${part('year')}-${part('month')}-${part('day')}`
  } catch {
    return undefined
  }
}

/**
 * An instant in short, in the reader's language and by the calendar of their browser: today
 * its time ("14:05"), earlier this year its day and month ("8 Dec"), before then its date in
 * short ("14/06/2025"). An instant later than now, from a clock running ahead, reads the same way.
 */
export function shortTime(iso: string, now: number, locale: Locale): string {
  const at = new Date(iso)
  const today = new Date(now)
  const thisYear = at.getFullYear() === today.getFullYear()
  const sameDay = thisYear && at.getMonth() === today.getMonth() && at.getDate() === today.getDate()
  const options: Intl.DateTimeFormatOptions = sameDay ? { timeStyle: 'short' }
    : thisYear ? { day: 'numeric', month: 'short' }
      : { dateStyle: 'short' }
  return new Intl.DateTimeFormat(formattingLocale(locale), options).format(at)
}

/** Where the day of `at` falls by the calendar of the reader's browser, seen from `now`. */
export function dayOf(at: string, now: number): 'today' | 'yesterday' | 'another' {
  const then = new Date(at)
  const today = new Date(now)
  const sameDay = (a: Date, b: Date) =>
    a.getFullYear() === b.getFullYear() && a.getMonth() === b.getMonth() && a.getDate() === b.getDate()
  if (sameDay(then, today)) return 'today'
  // The day before by the calendar, whatever the length of the day the clocks change on.
  const dayBefore = new Date(today.getFullYear(), today.getMonth(), today.getDate() - 1)
  return sameDay(then, dayBefore) ? 'yesterday' : 'another'
}

/** The time of an instant in short, in the reader's language: "14:05". */
export const timeOfDay = (at: string, locale: Locale) =>
  new Intl.DateTimeFormat(formattingLocale(locale), { timeStyle: 'short' }).format(new Date(at))
