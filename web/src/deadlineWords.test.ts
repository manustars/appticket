import { afterAll, beforeAll, describe, expect, it, vi } from 'vitest'
import type { SlaPriorityTimes, TicketDeadline, TicketDetail } from './api/client'
import { dueWords, lateWords, rowDeadline, ticketDeadline } from './deadlineWords'
import type { Catalog } from './i18n/catalog'
import english from './i18n/locales/en.json'
import italian from './i18n/locales/it.json'
import { createI18n } from './i18n/translate'

const en = createI18n({ locale: 'en', catalog: english }, () => {})
const itWords = createI18n({ locale: 'it', catalog: italian as Catalog }, () => {})
// A browser that names no language, so that each language formats in its default variant, whatever
// machine the tests run on.
beforeAll(() => {
  vi.stubGlobal('navigator', { languages: [], language: '' })
})
afterAll(() => {
  vi.unstubAllGlobals()
})

/** By the calendar of the machine the tests run on, as the reader's browser does. */
const local = (...at: [number, number, number, number, number]) => new Date(...at).toISOString()

describe('when a deadline is due', () => {
  const now = new Date(2026, 11, 27, 10, 0).getTime()
  it('says the time alone only of today', () => {
    expect(dueWords(local(2026, 11, 27, 14, 5), now, en)).toBe('today, 14:05')
    expect(dueWords(local(2026, 11, 27, 14, 5), now, itWords)).toBe('oggi, 14:05')
  })
  it('says the day and the time of another day, before or after', () => {
    expect(dueWords(local(2026, 11, 28, 9, 0), now, en)).toBe('28 Dec, 09:00')
    expect(dueWords(local(2026, 11, 25, 9, 0), now, itWords)).toBe('25 dic, 09:00')
  })
  it('says yesterday with its time, as the bench calls it', () => {
    expect(dueWords(local(2026, 11, 26, 9, 0), now, en)).toBe('yesterday, 09:00')
    expect(dueWords(local(2026, 11, 26, 9, 0), now, itWords)).toBe('ieri, 09:00')
  })
  it('says the year when it is not this one', () => {
    expect(dueWords(local(2027, 0, 4, 9, 0), now, en)).toBe('04/01/2027, 09:00')
  })
})

describe('by how much a deadline was late', () => {
  it('is told in hours, however long', () => {
    expect(lateWords({ late_seconds: 34920 }, en)).toBe('9 h 42')
    expect(lateWords({ late_seconds: 30 }, en)).toBe('less than 1 min')
  })
  it('says when no hour of the SLA went by, and when they cannot be counted', () => {
    expect(lateWords({ late_seconds: 0 }, en)).toBe("only outside the SLA's hours")
    expect(lateWords({ late_seconds: null }, itWords)).toBe('non si può contare')
  })
})

/** Sunday 27 December 2026, 10:42 and a half. */
const at = new Date(2026, 11, 27, 10, 42, 30).getTime()
const minutes = (count: number) => count * 60_000
const inMs = (ms: number) => new Date(at + ms).toISOString()
const deadline = (state: TicketDeadline['state'], due_at: string | null, more: Partial<TicketDeadline> = {}): TicketDeadline =>
  ({ kind: 'solution', state, due_at, nearest: due_at !== null, ...more })

describe("a row's nearest deadline", () => {
  const first = { kind: 'first_response' } as const
  it.each<[string, TicketDeadline, string, string, string]>([
    ['due today, by its time', deadline('running', local(2026, 11, 27, 14, 30), first),
      'running', 'Reply by 14:30', 'Risposta entro le 14:30'],
    ['due another day, by the day too', deadline('running', local(2026, 11, 28, 9, 0)),
      'running', 'Solution by 28 Dec, 09:00', 'Soluzione entro: 28 dic, 09:00'],
    ['due another year, by the year too', deadline('running', local(2027, 0, 8, 9, 0)),
      'running', 'Solution by 08/01/2027, 09:00', 'Soluzione entro: 08/01/27, 09:00'],
    ['at risk, by the whole minutes left', deadline('at_risk', inMs(minutes(9) - 1)),
      'near', 'Solution in 8 min', 'Soluzione tra 8 min'],
    ['at risk for one minute more', deadline('at_risk', inMs(minutes(1)), first),
      'near', 'Reply in 1 min', 'Risposta tra 1 min'],
    ['at risk with seconds left, never in 0 min', deadline('at_risk', inMs(minutes(1) - 1)),
      'near', 'Solution in less than 1 min', 'Soluzione tra meno di 1 min'],
    ['at risk at its very instant, not missed yet', deadline('at_risk', inMs(0)),
      'near', 'Solution in less than 1 min', 'Soluzione tra meno di 1 min'],
    ['at risk for hours', deadline('at_risk', inMs(minutes(125))),
      'near', 'Solution in 2 h 05', 'Soluzione tra 2 h 05'],
    // The night between is not part of the time the SLA counts, so it is not said to be left.
    ['at risk until another day, by when', deadline('at_risk', local(2026, 11, 28, 9, 10)),
      'near', 'Solution by 28 Dec, 09:10, at risk', 'Soluzione entro: 28 dic, 09:10, a rischio'],
    ['missed by minutes', deadline('missed', inMs(-minutes(12)), first),
      'past', 'Reply late by 12 min', 'Risposta in ritardo di 12 min'],
    ['missed by seconds', deadline('missed', inMs(-1)),
      'past', 'Solution late by less than 1 min', 'Soluzione in ritardo di meno di 1 min'],
    ['missed by hours', deadline('missed', inMs(-minutes(130))),
      'past', 'Solution late by 2 h 10', 'Soluzione in ritardo di 2 h 10'],
    ['missed by a day', deadline('missed', inMs(-minutes(24 * 60))),
      'past', 'Solution late by 1 day', 'Soluzione in ritardo di 1 giorno'],
    ['missed by many days', deadline('missed', inMs(-minutes(40 * 24 * 60))),
      'past', 'Solution late by 40 days', 'Soluzione in ritardo di 40 giorni'],
  ])('%s', (_, nearest, standing, english, inItalian) => {
    expect(rowDeadline([nearest], at, en)).toEqual({ standing, words: english })
    expect(rowDeadline([nearest], at, itWords)).toEqual({ standing, words: inItalian })
  })

  it('says minutes left also across midnight', () => {
    const late = new Date(2026, 11, 27, 23, 50).getTime()
    expect(rowDeadline([deadline('at_risk', local(2026, 11, 28, 0, 10))], late, en)?.words).toBe('Solution in 20 min')
  })

  it('is missed once the clock is past it, whatever the core said last', () => {
    const past = inMs(-1000)
    expect(rowDeadline([deadline('running', past)], at, en)).toEqual({ standing: 'past', words: 'Solution late by less than 1 min' })
    expect(rowDeadline([deadline('at_risk', past)], at, en)?.standing).toBe('past')
  })

  it('stays missed when the core says so and the clock is behind', () => {
    expect(rowDeadline([deadline('missed', inMs(minutes(3)))], at, en))
      .toEqual({ standing: 'past', words: 'Solution late by less than 1 min' })
  })

  it('is the one marked nearest, not the first of its kind', () => {
    const replaced = deadline('missed', inMs(-minutes(600)), { nearest: false })
    expect(rowDeadline([replaced, deadline('at_risk', inMs(minutes(8)))], at, en)?.words).toBe('Solution in 8 min')
  })

  it('is none without deadlines, with them stopped or all ended', () => {
    expect(rowDeadline([], at, en)).toBe(null)
    expect(rowDeadline([deadline('stopped', null)], at, en)).toBe(null)
    expect(rowDeadline([deadline('missed', inMs(-minutes(5)), { nearest: false })], at, en)).toBe(null)
  })
})

describe("the open ticket's deadline in a sentence", () => {
  const both: SlaPriorityTimes = {
    first_response: { amount: 1, unit: 'hours' }, solution: { amount: 3, unit: 'working_days' }, at_all_hours: false,
  }
  const ticket = (deadlines: TicketDeadline[], more: Partial<TicketDetail> = {}, times: SlaPriorityTimes = both) => ({
    state: 'open', priority: 'high', waiting_reason: null, agreed_date: null, deadlines,
    sla: { id: 's', name: 'Standard', version: 1, times }, ...more,
  }) as TicketDetail
  const says = (of: TicketDetail, i18n = en) => {
    const { standing, words, sla } = ticketDeadline(of, at, i18n)
    return [standing, words, sla]
  }

  it('says by when, with the time the SLA gives the priority for it', () => {
    const reply = ticket([deadline('running', local(2026, 11, 27, 14, 30), { kind: 'first_response' })])
    expect(says(reply)).toEqual(['running', 'Reply by 14:30.', 'SLA Standard, High priority: 1 hour.'])
    expect(says(reply, itWords)).toEqual(['running', 'Risposta entro le 14:30.', 'SLA Standard, priorità Alta: 1 ora.'])
    const solution = ticket([deadline('running', local(2026, 11, 28, 9, 0))])
    expect(says(solution)).toEqual(['running', 'Solution by 28 Dec, 09:00.', 'SLA Standard, High priority: 3 working days.'])
    expect(says(solution, itWords)[2]).toBe('SLA Standard, priorità Alta: 3 giorni lavorativi.')
  })

  it.each<[string, TicketDeadline, string, string, string]>([
    ['how little is left', deadline('at_risk', local(2026, 11, 27, 10, 51)),
      'near', 'Solution by 10:51. Only 8 min left.', 'Soluzione entro le 10:51. Manca poco: 8 min.'],
    ['that seconds are left', deadline('at_risk', local(2026, 11, 27, 10, 43)),
      'near', 'Solution by 10:43. Only seconds left.', 'Soluzione entro le 10:43. Manca poco: pochi secondi.'],
    ['that it is at risk until another day', deadline('at_risk', local(2026, 11, 28, 9, 10)),
      'near', 'Solution by 28 Dec, 09:10, at risk.', 'Soluzione entro: 28 dic, 09:10, a rischio.'],
    ['when it was due and how late it is', deadline('missed', local(2026, 11, 27, 10, 30)),
      'past', 'Solution was due today, 10:30. It is late by 12 min.', 'Soluzione: scaduta oggi, 10:30. In ritardo di 12 min.'],
    ['the same of another day', deadline('missed', local(2026, 11, 25, 10, 30)),
      'past', 'Solution was due 25 Dec, 10:30. It is late by 2 days.', 'Soluzione: scaduta 25 dic, 10:30. In ritardo di 2 giorni.'],
  ])('says %s', (_, nearest, standing, english, inItalian) => {
    expect(says(ticket([nearest])).slice(0, 2)).toEqual([standing, english])
    expect(says(ticket([nearest]), itWords).slice(0, 2)).toEqual([standing, inItalian])
  })

  it.each<[Partial<TicketDetail>, string, string]>([
    [{ waiting_reason: 'customer' }, 'Solution time stopped: waiting for the customer.', 'Tempo di soluzione fermo: in attesa del cliente.'],
    [{ waiting_reason: 'third_party' }, 'Solution time stopped: waiting for a supplier or another third party.',
      'Tempo di soluzione fermo: in attesa di un fornitore o di un altro terzo.'],
    [{ waiting_reason: 'agreed_intervention', agreed_date: '2027-01-08' },
      'Solution time stopped: intervention agreed, 8 Jan 2027.', 'Tempo di soluzione fermo: intervento concordato, 8 gen 2027.'],
    // One whose time could not be counted as its ticket was opened again stays stopped.
    [{ state: 'open' }, 'Solution time stopped.', 'Tempo di soluzione fermo.'],
  ])('says that the time is stopped and why: %o', (more, english, inItalian) => {
    const stopped = ticket([deadline('missed', inMs(-minutes(600)), { nearest: false }), deadline('stopped', null)],
      { state: 'waiting', ...more })
    expect(says(stopped)).toEqual(['stopped', english, 'SLA Standard, High priority: 3 working days.'])
    expect(says(stopped, itWords)[1]).toBe(inItalian)
  })

  it('says the deadline still to come rather than the one stopped', () => {
    const waiting = ticket(
      [deadline('running', local(2026, 11, 27, 14, 30), { kind: 'first_response' }), deadline('stopped', null)],
      { state: 'waiting', waiting_reason: 'customer' })
    expect(says(waiting)[1]).toBe('Reply by 14:30.')
  })

  it.each(['resolved', 'closed'] as const)('says how the last solution of a %s ticket was', (state) => {
    const replaced = deadline('missed', inMs(-minutes(600)), { nearest: false })
    const met = deadline('met', inMs(minutes(60)), { nearest: false })
    expect(says(ticket([replaced, met], { state }))).toEqual(
      ['met', 'Solution deadline met.', 'SLA Standard, High priority: 3 working days.'])
    expect(says(ticket([replaced], { state }), itWords)[1]).toBe('Scadenza della soluzione mancata.')
    expect(says(ticket([replaced], { state }))[0]).toBe('past')
  })

  it('says what the SLA gives where there is no deadline to come', () => {
    const none = { first_response: null, solution: null, at_all_hours: false }
    expect(says(ticket([], {}, none))).toEqual([null, 'No deadline now.', 'SLA Standard, High priority: no times.'])
    expect(says(ticket([], {}, none), itWords)).toEqual(
      [null, 'Nessuna scadenza ora.', 'SLA Standard, priorità Alta: nessun tempo.'])
    // Opened by hand, with a time for the first response alone.
    expect(says(ticket([], {}, { ...none, first_response: { amount: 30, unit: 'minutes' } }))[2]).toBe(
      'SLA Standard, High priority: first response in 30 minutes, no solution time.')
    // An open ticket is not judged at the solution it had before.
    expect(says(ticket([deadline('missed', inMs(-minutes(600)), { nearest: false })], {}, none))[1]).toBe('No deadline now.')
  })

  it('says that there is no SLA', () => {
    expect(says(ticket([], { sla: null }))).toEqual([null, 'This ticket has no SLA.', null])
    expect(says(ticket([], { sla: null }), itWords)).toEqual([null, 'Questo ticket non ha uno SLA.', null])
  })
})
