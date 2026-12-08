// How an instant reads in short where many stand together, as in the ticket lists' column of when
// each ticket was updated; its exact date and time stay one press away (Instant.tsx).
import { formattingLocale, type Locale } from './i18n/locale'

/**
 * An instant in short, in the agent's language and by the calendar of the agent's browser: today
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
