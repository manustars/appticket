// Turns a catalog and a locale into the functions components use.
import { createElement, Fragment, type ReactNode } from 'react'
import { BrokenOff, notFromOwnPages, Refused } from '../api/client'
import type { Key, Plural, RichVars, Vars } from './catalog'
import { formattingLocale, type Loaded, type Locale } from './locale'

export interface I18n {
  locale: Locale
  /** Switches language once its catalog has loaded. */
  setLocale: (locale: Locale) => void
  /** The message as text, its placeholders filled in. */
  t: <K extends Key>(key: K, ...vars: Vars<K>) => string
  /** The message with elements in it: placeholders take nodes, tags take a wrapper. */
  rich: <K extends Key>(key: K, vars: RichVars<K>) => ReactNode
  formatTime: (iso: string) => string
  formatNumber: (value: number) => string
  /**
   * What to tell the agent about a failed call: the sentence of its code when the core refused with one
   * the UI knows, else the core's own text, as it sent it.
   */
  errorText: (error: unknown) => string
}

/** The refusals the core names with a code, each with its sentence in the agent's language. */
const refusals: Partial<Record<NonNullable<Refused['code']>, Key>> = {
  // A date can be past where the core is while it is not where the browser is, or while the page
  // was left open overnight.
  agreed_date_past: 'error.agreedDatePast',
  // A message can reopen the ticket while its waiting reason is being changed.
  ticket_not_waiting: 'error.ticketNotWaiting',
  // The ticket can change between what the bench offers and what is asked for.
  solution_missing: 'error.solutionMissing',
  ticket_not_resolved: 'error.ticketNotResolved',
  // A message where the help desk sends no mail, and the children of a parent resolved in notes where it does.
  mail_not_configured: 'error.mailNotConfigured',
  mail_configured: 'error.mailConfigured',
  // Any screen that registers an address can be refused so: the customer's and the requester's
  // pages, a new ticket and the inbox.
  address_outside_domains: 'error.addressOutsideDomains',
  // An SLA as it is made, renamed and edited.
  sla_name_missing: 'error.slaNameMissing',
  sla_name_too_long: 'error.slaNameTooLong',
  sla_name_not_on_one_line: 'error.slaNameNotOnOneLine',
  sla_name_taken: 'error.slaNameTaken',
  retired_sla_changed: 'error.retiredSlaChanged',
  day_hours_not_written: 'error.dayHoursNotWritten',
  day_closes_before_it_opens: 'error.dayClosesBeforeItOpens',
  day_with_two_intervals: 'error.dayWithTwoIntervals',
  closed_day_not_a_day: 'error.closedDayNotADay',
  too_many_closed_days: 'error.tooManyClosedDays',
  sla_time_under_one: 'error.slaTimeUnderOne',
  sla_time_without_coverage: 'error.slaTimeWithoutCoverage',
  sla_time_too_far: 'error.slaTimeTooFar',
  // What counts by the day of the help desk's time zone: an SLA's times, a date agreed, the statistics.
  installation_time_zone_unknown: 'error.installationTimeZoneUnknown',
  // The administration's SLA tab, and the last two a customer's page too.
  retired_sla_as_default: 'error.retiredSlaAsDefault',
  sla_already_retired: 'error.slaAlreadyRetired',
  retiring_default_sla: 'error.retiringDefaultSla',
  unknown_time_zone: 'error.unknownTimeZone',
  share_to_respect_out_of_range: 'error.shareToRespectOutOfRange',
  at_risk_out_of_range: 'error.atRiskOutOfRange',
  // The statistics export.
  too_many_exports: 'error.tooManyExports',
  // The what-if beside the form of an SLA.
  too_many_what_ifs: 'error.tooManyWhatIfs',
  what_if_too_long: 'error.whatIfTooLong',
}

// A tag with what it wraps, or a placeholder.
const token = /<(\w+)>([\s\S]*?)<\/\1>|\{(\w+)\}/g

export function createI18n({ locale, catalog }: Loaded, setLocale: (locale: Locale) => void): I18n {
  const formatting = formattingLocale(locale)
  const plurals = new Intl.PluralRules(formatting)
  const numbers = new Intl.NumberFormat(formatting)
  const dates = new Intl.DateTimeFormat(formatting, { dateStyle: 'short', timeStyle: 'short' })

  function template(key: Key, count: unknown): string {
    const message: string | Plural = catalog[key]
    if (typeof message === 'string') return message
    const category = typeof count === 'number' ? plurals.select(count) : 'other'
    return message[category] ?? message.other
  }

  function value(name: string, vars: Record<string, unknown>): unknown {
    const v = vars[name]
    if (name === 'count' && typeof v === 'number') return numbers.format(v)
    return v === undefined ? `{${name}}` : v
  }

  /** Splits a message into text and the values of its placeholders and tags. */
  function parts(text: string, vars: Record<string, unknown>): unknown[] {
    const out: unknown[] = []
    let last = 0
    for (const match of text.matchAll(token)) {
      if (match.index > last) out.push(text.slice(last, match.index))
      const [, tag, inner, name] = match
      if (tag !== undefined) {
        const wrap = vars[tag]
        const content = parts(inner, vars)
        out.push(typeof wrap === 'function' ? wrap(createElement(Fragment, null, ...(content as ReactNode[]))) : content.join(''))
      } else {
        out.push(value(name, vars))
      }
      last = match.index + match[0].length
    }
    if (last < text.length) out.push(text.slice(last))
    return out
  }

  return {
    locale,
    setLocale,
    t: (key, ...vars) => {
      const values: Record<string, unknown> = vars[0] ?? {}
      return parts(template(key, values.count), values).join('')
    },
    rich: (key, vars) => {
      const values = vars as Record<string, unknown>
      return createElement(Fragment, null, ...(parts(template(key, values.count), values) as ReactNode[]))
    },
    formatTime: (iso) => dates.format(new Date(iso)),
    formatNumber: (n) => numbers.format(n),
    errorText: (error) => {
      if (error instanceof BrokenOff) return catalog['error.brokenOff']
      if (!(error instanceof Refused)) return catalog['error.unreachable']
      // Any change can be refused so.
      if (notFromOwnPages(error)) return catalog['error.notFromOwnPages']
      const sentence = error.code && refusals[error.code]
      return sentence ? template(sentence, undefined) : error.message
    },
  }
}
