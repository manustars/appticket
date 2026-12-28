// The report for a customer: what it leaves out of the statistics, and what its head says.
import { describe, expect, it } from 'vitest'
import type { CustomerSla, Sla, SlaContent } from './api/client'
import { inReport, isTold, reportHoursWords, reportScope, reportTabs, slaOf } from './customerReport'
import type { Catalog } from './i18n/catalog'
import en from './i18n/locales/en.json'
import italian from './i18n/locales/it.json'
import { createI18n } from './i18n/translate'
import { defaultStatisticsFilters } from './route'
import { statisticsTabs } from './statisticsTabs'

const english = createI18n({ locale: 'en', catalog: en as Catalog }, () => {})
const inItalian = createI18n({ locale: 'it', catalog: italian as Catalog }, () => {})

const content: SlaContent = {
  coverage: [{ day: 'monday', opens: '08:30', closes: '18:00' }], national_holidays_closed: true, closed_days: [], times: {},
}
const HOUR = 60 * 60

describe('the tabs of a report', () => {
  it('are those of the page without the team, and none is called after the customers', () => {
    const tabs = reportTabs(statisticsTabs)
    expect(tabs.map(({ id }) => id)).toEqual(['overview', 'sla', 'times', 'customers'])
    expect(tabs.map(({ label }) => english.t(label))).toEqual(['Overview', 'SLA', 'Times', 'Topics and assets'])
  })
})

describe('the figures of a report', () => {
  it('are all but those that are the help desk\'s own, which the page has', () => {
    const own = Object.entries(inReport).flatMap(([tab, figures]) => (
      Object.entries(figures).filter(([, told]) => !told).map(([figure]) => `${tab}: ${figure}`)))
    expect(own).toEqual([
      'overview: at_risk_now',
      'sla: default_sla', 'sla: inbox_sorted', 'sla: now', 'sla: by_customer',
      'customers: customers_with_ticket', 'customers: by_customer', 'customers: solutions_left_out', 'customers: hours',
      'customers: requesters',
    ])
    const report = { customer: 'Brightfield', sla: null }
    expect(isTold(report, 'sla', 'inbox_sorted')).toBe(false)
    expect(isTold(report, 'sla', 'missed_deadlines')).toBe(true)
    expect(isTold(null, 'sla', 'inbox_sorted')).toBe(true)
  })
})

describe('the SLA of a report', () => {
  const slas = [
    { id: 's1', name: 'Standard', is_default: true, retired_at: null, version: { content } },
    { id: 's2', name: 'Gold', is_default: false, retired_at: '2026-11-27T10:00:00Z', version: { content: { ...content, coverage: [] } } },
  ] as unknown as Sla[]
  const customer = (sla: Partial<CustomerSla>) => ({ sla: { retired: false, ...sla } as CustomerSla })

  it('is the one the choice comes to: the default, or one by name, retired or not', () => {
    expect(slaOf(customer({ choice: 'default', id: 's1' }), slas)).toBe(slas[0].version.content)
    expect(slaOf(customer({ choice: 'named', id: 's2', retired: true }), slas)).toBe(slas[1].version.content)
  })

  it('is none for a customer without one, and on the default while there is no SLA', () => {
    expect(slaOf(customer({ choice: 'none' }), slas)).toBeNull()
    expect(slaOf(customer({ choice: 'default', id: null }), [])).toBeNull()
  })
})

describe('what a report is of', () => {
  const filters = { ...defaultStatisticsFilters, customer: 'c1' }
  const names = { customer: null, topic: 'Printers', agent: null }

  it('is the period alone, as the customer is in the title', () => {
    expect(reportScope('1 – 31 Mar 2026', filters, names, english)).toBe('1 – 31 Mar 2026')
  })

  it('is said to be a part of the tickets when it is', () => {
    expect(reportScope('1 – 31 Mar 2026', { ...filters, topic: 't1', priority: 'high' }, names, english))
      .toBe('1 – 31 Mar 2026, topic Printers, priority High')
  })
})

describe('the hours of a report', () => {
  const hours = { counted: 'sla', default_sla: { name: 'Standard', content }, day_seconds: 9.5 * HOUR } as const

  it('are never said by the default SLA\'s name, nor by its hours to a customer with an SLA', () => {
    const words = reportHoursWords(hours, { ...content, coverage: [] }, english)
    // Whose day it is, as one of the customer's own SLA can be of other hours.
    expect(words).toMatch(/^Times count in the hours of each ticket's SLA.* worth 9 h 30, the longest of the default SLA;/)
    expect(words).not.toMatch(/Standard|08:30/)
  })

  it('are told to a customer without an SLA, whose tickets count in them', () => {
    const words = reportHoursWords(hours, null, inItalian)
    expect(words).toContain('Le ore dello SLA predefinito: lunedì dalle 08:30 alle 18:00. Giorni di chiusura: festività nazionali.')
    expect(words).not.toContain('Standard')
  })

  it('make no day where they have none', () => {
    expect(reportHoursWords({ ...hours, day_seconds: null }, content, english)).not.toMatch(/worth/)
  })

  it('are the clock\'s when they are chosen, and while there is no SLA', () => {
    const day = { counted: 'clock', day_seconds: 24 * HOUR } as const
    for (const usual of [hours.default_sla, null]) {
      expect(reportHoursWords({ ...day, default_sla: usual }, null, english)).toMatch(/^Times count by the clock.* worth 24 h\.$/)
    }
  })
})
