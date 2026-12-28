import { afterAll, beforeAll, describe, expect, it, vi } from 'vitest'
import type { SlaPriorityTimes, TicketDeadline, TicketDetail } from './api/client'
import { atRiskLines, dueWords, lateWords, rowDeadline, ticketDeadline, wordsChangeIn } from './deadlineWords'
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
  ({ kind: 'solution', state, due_at, seconds_left: null, nearest: due_at !== null, ...more })
const both: SlaPriorityTimes = {
  first_response: { amount: 1, unit: 'hours' }, solution: { amount: 3, unit: 'working_days' }, at_all_hours: false,
}
const standard = (times = both) => ({ id: 's', name: 'Standard', version: 1, times })
const row = (...deadlines: TicketDeadline[]) => ({ deadlines, sla: standard() })
const onCall = (...deadlines: TicketDeadline[]) => ({ deadlines, sla: standard({ ...both, at_all_hours: true }) })

describe("a row's nearest deadline", () => {
  const first = { kind: 'first_response' } as const
  it.each<[string, TicketDeadline, string, string, string]>([
    ['due today, by its time', deadline('running', local(2026, 11, 27, 14, 30), first),
      'running', 'Reply by 14:30', 'Risposta entro le 14:30'],
    ['due another day, by the day too', deadline('running', local(2026, 11, 28, 9, 0)),
      'running', 'Solution by Mon 28 Dec, 09:00', 'Soluzione entro lun 28 dic, 09:00'],
    ['due another year, by the year too', deadline('running', local(2027, 0, 8, 9, 0)),
      'running', 'Solution by Fri, 8 Jan 2027, 09:00', 'Soluzione entro ven 8 gen 2027, 09:00'],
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
    // The night between is no time the SLA counts: what is left is what the core counts in its hours.
    ['at risk until another day', deadline('at_risk', local(2026, 11, 28, 9, 10), { seconds_left: 2459 }),
      'near', 'Solution by Mon 28 Dec, 09:10: 40 min left', 'Soluzione entro lun 28 dic, 09:10: ancora 40 min'],
    ['at risk until another day with seconds left', deadline('at_risk', local(2026, 11, 28, 8, 30), { seconds_left: 59 }),
      'near', 'Solution by Mon 28 Dec, 08:30: less than 1 min left', 'Soluzione entro lun 28 dic, 08:30: ancora meno di 1 min'],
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
    expect(rowDeadline(row(nearest), at, en)).toEqual({ standing, words: english })
    expect(rowDeadline(row(nearest), at, itWords)).toEqual({ standing, words: inItalian })
  })

  it('counts the night of a time at all hours', () => {
    const late = new Date(2026, 11, 27, 23, 0).getTime()
    const due = deadline('at_risk', local(2026, 11, 28, 0, 50), { seconds_left: 6600 })
    expect(rowDeadline(onCall(due), late, en)?.words).toBe('Solution in 1 h 50')
    expect(rowDeadline(onCall(due), late, itWords)?.words).toBe('Soluzione tra 1 h 50')
  })

  it.each<[string, number, number, number, string]>([
    ['before closing time', 28, 17, 50, 'Solution by Tue 29 Dec, 09:10: 50 min left'],
    ['in the evening', 28, 23, 59, 'Solution by Tue 29 Dec, 09:10: 40 min left'],
    ['at midnight', 29, 0, 0, 'Solution by 09:10: 40 min left'],
    ['before the opening', 29, 7, 0, 'Solution by 09:10: 40 min left'],
    ['at the opening', 29, 8, 30, 'Solution in 40 min'],
    ['in the last minutes', 29, 9, 2, 'Solution in 8 min'],
  ])('says as much left, or less, as time passes over a night: %s', (_, day, hour, minute, english) => {
    const now = new Date(2026, 11, day, hour, minute).getTime()
    // As the core counts them, from 8:30 to 18:00.
    const evening = Math.max(0, new Date(2026, 11, 28, 18, 0).getTime() - now)
    const morning = new Date(2026, 11, 29, 9, 10).getTime() - Math.max(now, new Date(2026, 11, 29, 8, 30).getTime())
    const due = deadline('at_risk', local(2026, 11, 29, 9, 10), { seconds_left: (evening + morning) / 1000 })
    expect(rowDeadline(row(due), now, en)?.words).toBe(english)
  })

  it.each<[number, number, number, string]>([
    [28, 23, 59, 'Solution in 9 h 11'],
    [29, 0, 0, 'Solution in 9 h 10'],
    [29, 7, 0, 'Solution in 2 h 10'],
  ])('goes by the clock all night at all hours: on %i at %i:%i', (day, hour, minute, english) => {
    const now = new Date(2026, 11, day, hour, minute).getTime()
    const due = new Date(2026, 11, 29, 9, 10).getTime()
    const atRisk = deadline('at_risk', new Date(due).toISOString(), { seconds_left: (due - now) / 1000 })
    expect(rowDeadline(onCall(atRisk), now, en)?.words).toBe(english)
  })

  it('goes by the clock between two readings of the core, and when the clocks differ by little', () => {
    const due = deadline('at_risk', inMs(minutes(8) + 20_000), { seconds_left: 8 * 60 + 50 })
    expect(rowDeadline(row(due), at, en)?.words).toBe('Solution in 8 min')
    expect(rowDeadline(row({ ...due, seconds_left: 8 * 60 + 5 }), at, en)?.words).toBe('Solution in 8 min')
  })

  it('never says that more is left than the clock has until it is due', () => {
    const late = new Date(2026, 11, 27, 23, 55).getTime()
    const due = deadline('at_risk', local(2026, 11, 28, 0, 10), { seconds_left: 1800 })
    expect(rowDeadline(row(due), late, en)?.words).toBe('Solution in 15 min')
  })

  it('is missed once the clock is past it, whatever the core said last', () => {
    const past = inMs(-1000)
    expect(rowDeadline(row(deadline('running', past)), at, en)).toEqual({ standing: 'past', words: 'Solution late by less than 1 min' })
    expect(rowDeadline(row(deadline('at_risk', past)), at, en)?.standing).toBe('past')
  })

  it('stays missed when the core says so and the clock is behind', () => {
    expect(rowDeadline(row(deadline('missed', inMs(minutes(3)))), at, en))
      .toEqual({ standing: 'past', words: 'Solution late by less than 1 min' })
  })

  it('is the one marked nearest, not the first of its kind', () => {
    const replaced = deadline('missed', inMs(-minutes(600)), { nearest: false })
    expect(rowDeadline(row(replaced, deadline('at_risk', inMs(minutes(8)))), at, en)?.words).toBe('Solution in 8 min')
  })

  it('is none without deadlines, with them stopped or all ended', () => {
    expect(rowDeadline(row(), at, en)).toBe(null)
    expect(rowDeadline(row(deadline('stopped', null)), at, en)).toBe(null)
    expect(rowDeadline(row(deadline('missed', inMs(-minutes(5)), { nearest: false })), at, en)).toBe(null)
  })
})

describe("the open ticket's deadline in a sentence", () => {
  const ticket = (deadlines: TicketDeadline[], more: Partial<TicketDetail> = {}, times: SlaPriorityTimes = both) => ({
    state: 'open', priority: 'high', waiting_reason: null, agreed_date: null, deadlines,
    sla: standard(times), ...more,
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
    expect(says(solution)).toEqual(['running', 'Solution by Mon 28 Dec, 09:00.', 'SLA Standard, High priority: 3 working days.'])
    expect(says(solution, itWords)[2]).toBe('SLA Standard, priorità Alta: 3 giorni lavorativi.')
  })

  it.each<[string, TicketDeadline, string, string, string]>([
    ['how little is left', deadline('at_risk', local(2026, 11, 27, 10, 51)),
      'near', 'Solution by 10:51. Only 8 min left.', 'Soluzione entro le 10:51. Manca poco: 8 min.'],
    ['that seconds are left', deadline('at_risk', local(2026, 11, 27, 10, 43)),
      'near', 'Solution by 10:43. Only seconds left.', 'Soluzione entro le 10:43. Manca poco: pochi secondi.'],
    ['how little is left of the hours of the SLA until another day', deadline('at_risk', local(2026, 11, 28, 9, 10), { seconds_left: 2400 }),
      'near', "Solution by Mon 28 Dec, 09:10. Only 40 min of the SLA's hours left.",
      'Soluzione entro lun 28 dic, 09:10. Manca poco: 40 min nelle ore dello SLA.'],
    ['how late it is and when it was due', deadline('missed', local(2026, 11, 27, 10, 30)),
      'past', 'Solution late by 12 min: it was due today, 10:30.', 'Soluzione in ritardo di 12 min: scadeva oggi, 10:30.'],
    ['the same of the day before', deadline('missed', local(2026, 11, 26, 10, 30)),
      'past', 'Solution late by 1 day: it was due yesterday, 10:30.', 'Soluzione in ritardo di 1 giorno: scadeva ieri, 10:30.'],
    ['the same of another day', deadline('missed', local(2026, 11, 24, 10, 30)),
      'past', 'Solution late by 3 days: it was due Thu 24 Dec, 10:30.', 'Soluzione in ritardo di 3 giorni: scadeva gio 24 dic, 10:30.'],
  ])('says %s', (_, nearest, standing, english, inItalian) => {
    expect(says(ticket([nearest])).slice(0, 2)).toEqual([standing, english])
    expect(says(ticket([nearest]), itWords).slice(0, 2)).toEqual([standing, inItalian])
  })

  it.each<[Partial<TicketDetail>, string, string]>([
    [{ waiting_reason: 'customer' }, 'Solution time stopped: waiting for the customer.', 'Tempo di soluzione fermo: in attesa del cliente.'],
    [{ waiting_reason: 'third_party' }, 'Solution time stopped: waiting for a supplier or another third party.',
      'Tempo di soluzione fermo: in attesa di un fornitore o di un altro terzo.'],
    [{ waiting_reason: 'agreed_intervention', agreed_date: '2027-01-08' },
      'Solution time stopped: intervention agreed for Fri, 8 Jan 2027.', 'Tempo di soluzione fermo: intervento concordato per ven 8 gen 2027.'],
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
    // Without the time the SLA gives now: the priority or the customer may have changed since.
    expect(says(ticket([replaced, met], { state }))).toEqual(['met', 'Solution deadline met.', null])
    expect(says(ticket([replaced], { state }), itWords)[1]).toBe('Scadenza della soluzione mancata.')
    expect(says(ticket([replaced], { state }))[0]).toBe('past')
  })

  it('says what the SLA gives where there is no deadline to come', () => {
    const none = { first_response: null, solution: null, at_all_hours: false }
    expect(says(ticket([], {}, none))).toEqual([null, 'No deadline now.', 'SLA Standard, High priority: no times.'])
    expect(says(ticket([], {}, none), itWords)).toEqual(
      [null, 'Nessuna scadenza in corso.', 'SLA Standard, priorità Alta: nessun tempo.'])
    // Opened by hand, with a time for the first response alone.
    expect(says(ticket([], {}, { ...none, first_response: { amount: 30, unit: 'minutes' } }))[2]).toBe(
      'SLA Standard, High priority: first response in 30 minutes, no solution time.')
    // An open ticket is not judged at the solution it had before.
    expect(says(ticket([deadline('missed', inMs(-minutes(600)), { nearest: false })], {}, none))[1]).toBe('No deadline now.')
  })

  it('says when the time counts at all hours', () => {
    const urgent = { first_response: null, solution: { amount: 4, unit: 'hours' as const }, at_all_hours: true }
    const running = ticket([deadline('running', local(2026, 11, 27, 14, 30))], {}, urgent)
    expect(says(running)[2]).toBe('SLA Standard, High priority at all hours: 4 hours.')
    expect(says(running, itWords)[2]).toBe('SLA Standard, priorità Alta a tutte le ore: 4 ore.')
    expect(says(ticket([], {}, urgent))[2]).toBe(
      'SLA Standard, High priority at all hours: solution in 4 hours, no first response time.')
    // Without a time there is nothing to count.
    expect(says(ticket([], {}, { ...urgent, solution: null }))[2]).toBe('SLA Standard, High priority: no times.')
  })

  it('says that there is no SLA', () => {
    expect(says(ticket([], { sla: null }))).toEqual([null, 'This ticket has no SLA.', null])
    expect(says(ticket([], { sla: null }), itWords)).toEqual([null, 'Questo ticket non ha uno SLA.', null])
  })
})

describe('when the words change by themselves', () => {
  /** What the row says as its words were last told, and as they are told again. */
  const around = (due: TicketDeadline) => {
    const change = wordsChangeIn(row(due), at)!
    return [at, at + change - 1, at + change].map((now) => rowDeadline(row(due), now, en)?.words)
  }
  it('is as a minute less is left', () => {
    expect(around(deadline('at_risk', inMs(minutes(8) + 20_000)))).toEqual(['Solution in 8 min', 'Solution in 8 min', 'Solution in 7 min'])
  })
  it.each(['running', 'at_risk'] as const)('is just past the due instant of one %s', (state) => {
    const [, before, after] = around(deadline(state, inMs(20_000)))
    expect(before).not.toMatch(/late/)
    expect(after).toBe('Solution late by less than 1 min')
  })
  it('is as it is late by a minute more', () => {
    expect(around(deadline('missed', inMs(-minutes(12) - 20_000)))).toEqual(
      ['Solution late by 12 min', 'Solution late by 12 min', 'Solution late by 13 min'])
  })
  it('is at midnight, when it is due on the day that begins', () => {
    const [, before, after] = around(deadline('running', local(2026, 11, 28, 9, 0)))
    expect([before, after]).toEqual(['Solution by Mon 28 Dec, 09:00', 'Solution by 09:00'])
  })
  it('is never without a deadline to come', () => {
    expect(wordsChangeIn(row(), at)).toBe(null)
    expect(wordsChangeIn(row(deadline('stopped', null)), at)).toBe(null)
  })
})

describe('how many tickets are past a deadline or near it', () => {
  it.each<[string, number | null, number, [string, string, string][]]>([
    ['nothing without an SLA', null, 0, []],
    ['nothing with none of them', 0, 0, []],
    ['one near', 1, 0, [['near', '1 near a deadline', '1 vicino alla scadenza']]],
    ['one past, and none near', 1, 1, [['past', '1 missed a deadline', '1 in ritardo']]],
    ['those past before the others, which are near', 5, 2, [
      ['past', '2 missed a deadline', '2 in ritardo'],
      ['near', '3 near a deadline', '3 vicini alla scadenza'],
    ]],
  ])('%s', (_, tickets, missed, expected) => {
    expect(atRiskLines({ tickets, missed }, en.t)).toEqual(expected.map(([standing, words]) => ({ standing, words })))
    expect(atRiskLines({ tickets, missed }, itWords.t)).toEqual(expected.map(([standing, , words]) => ({ standing, words })))
  })
})
