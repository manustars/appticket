// How an instant reads in short where many stand together, as when each ticket of a list was
// updated or each message of the inbox came; its exact date and time stay one press away
// (ShortInstant in Instant.tsx).
import { formattingLocale, type Locale } from './i18n/locale'

/** The day it is at `now` by the calendar of the reader's browser, as a date field writes it. */
export function dayAt(now: number): string {
  const day = new Date(now)
  const two = (n: number) => String(n).padStart(2, '0')
  return `${String(day.getFullYear()).padStart(4, '0')}-${two(day.getMonth() + 1)}-${two(day.getDate())}`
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
