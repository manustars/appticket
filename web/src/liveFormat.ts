// How the typed values of live details read in the agent's language (ADR 0018): a measure's value
// with its unit and, for a bar, how full it is; an instant as how long ago; and whether a value is
// old enough to say when it was read. The add-ons send numbers and instants without a language.
import type { DetailMeasure } from './api/client'
import { formattingLocale, type Locale } from './i18n/locale'

/** A value read longer ago than this says when it was read. */
const staleAfterMs = 15 * 60_000

/** Was the value read so long ago that agents should be told when? An instant ahead of now never is. */
export const isStale = (asOf: string | null | undefined, now: number) =>
  asOf != null && now - Date.parse(asOf) > staleAfterMs

/**
 * The age an add-on's panel says once for its values, as "updated 25 minutes ago" reads it: the one
 * more than half of them share, to the minute as shown, when it is old enough to be said and at
 * least two share it; null otherwise, each value then saying its own as before. `asOfs` are when
 * each value was read, null for one read now. A value is then told apart only when its age, as
 * shown, differs from the panel's (agedLike).
 */
export function panelAge(asOfs: readonly (string | null | undefined)[], now: number, locale: Locale): {
  /** The instant of the first value of that age, for the exact time on hover. */
  at: string
  /** That age as shown: "25 minutes ago". */
  shown: string
} | null {
  const counts = new Map<string, { at: string; count: number }>()
  for (const asOf of asOfs) {
    if (!asOf || !isStale(asOf, now)) continue
    const shown = relativeTime(asOf, now, locale)
    const group = counts.get(shown)
    if (group) group.count++
    else counts.set(shown, { at: asOf, count: 1 })
  }
  for (const [shown, { at, count }] of counts) {
    if (count >= 2 && count * 2 > asOfs.length) return { at, shown }
  }
  return null
}

/** Does a value read at `asOf` (null for now) show the same age as `shown`? */
export const agedLike = (asOf: string | null | undefined, shown: string, now: number, locale: Locale) =>
  relativeTime(asOf ?? new Date(now).toISOString(), now, locale) === shown

/** A measure as agents read it: its value with its unit, and its bar when it is one. */
export interface MeasureReading {
  value: string
  /** The largest the value can be, with its unit; null without one, and for a percentage out of 100. */
  max: string | null
  /**
   * How full the bar is, 0 to 1, a value below 0 or above the maximum filling none or all of it;
   * null without a bar.
   */
  fill: number | null
  /** How full, as a percentage, beside a bar of another unit; null otherwise. */
  share: string | null
}

/**
 * Sizes in base 1024 with the names monitoring tools give them (a 4 TB disk of 4000787030016 bytes
 * reads 3.64 TB, as in Zabbix), and speeds in base 1000.
 */
const byteNames = ['B', 'KB', 'MB', 'GB', 'TB', 'PB', 'EB']
const bitRateNames = ['bps', 'Kbps', 'Mbps', 'Gbps', 'Tbps']

/**
 * The value scaled to the largest of `names` that keeps it, once rounded, below `base`: 1023.999 GB
 * reads 1 TB, not 1,024 GB.
 */
function scaled(value: number, base: number, names: readonly string[], numbers: Intl.NumberFormat): string {
  // Rounded as `numbers` rounds, to two decimals.
  const rounded = (step: number) => Math.round((Math.abs(value) / base ** step) * 100) / 100
  let step = 0
  while (step < names.length - 1 && rounded(step) >= base) step++
  return `${numbers.format(value / base ** step)} ${names[step]}`
}

/** A measure's value, maximum and bar in the agent's language. */
export function readMeasure(m: DetailMeasure, locale: Locale): MeasureReading {
  const tag = formattingLocale(locale)
  const numbers = new Intl.NumberFormat(tag, { maximumFractionDigits: 2 })
  const percent = new Intl.NumberFormat(tag, { style: 'percent', maximumFractionDigits: 1 })
  const format = (n: number): string => {
    const unit = m.unit
    if (typeof unit === 'object') return `${numbers.format(n)} ${unit.text}`
    switch (unit) {
      case 'percent': return percent.format(n / 100)
      case 'bytes': return scaled(n, 1024, byteNames, numbers)
      case 'bits_per_second': return scaled(n, 1000, bitRateNames, numbers)
      case 'celsius': return new Intl.NumberFormat(tag, { style: 'unit', unit: 'celsius', maximumFractionDigits: 1 }).format(n)
      case 'rpm': return `${numbers.format(n)} rpm`
    }
  }
  const isPercent = m.unit === 'percent'
  const max = m.max ?? (isPercent ? 100 : null)
  if (max === null) return { value: format(m.value), max: null, fill: null, share: null }
  const fill = Math.min(1, Math.max(0, m.value / max))
  return {
    value: format(m.value),
    max: isPercent && max === 100 ? null : format(max),
    fill,
    share: isPercent ? null : percent.format(m.value / max),
  }
}

/**
 * A year as the calendar averages it. Days turn into years at two of these, so that the first count
 * of years is 2, never fewer than the days make.
 */
const yearSeconds = 365.25 * 86400

/**
 * An instant as how long ago it is, in the agent's language: "now" under a minute, then minutes,
 * hours up to two days, and days (never "yesterday", which a day and a half ago is not) up to two
 * years, then years. Each counts whole units, so 16 days and 20 hours is 16 days. An instant ahead
 * of now, as an add-on whose clock runs ahead gives, reads as now.
 */
export function relativeTime(iso: string, now: number, locale: Locale): string {
  const tag = formattingLocale(locale)
  const seconds = Math.max(0, (now - Date.parse(iso)) / 1000)
  if (seconds < 60) return new Intl.RelativeTimeFormat(tag, { numeric: 'auto' }).format(0, 'second')
  const [count, unit]: [number, Intl.RelativeTimeFormatUnit] =
    seconds < 3600 ? [seconds / 60, 'minute']
    : seconds < 48 * 3600 ? [seconds / 3600, 'hour']
    : seconds < 2 * yearSeconds ? [seconds / 86400, 'day']
    : [seconds / yearSeconds, 'year']
  return new Intl.RelativeTimeFormat(tag).format(-Math.floor(count), unit)
}
