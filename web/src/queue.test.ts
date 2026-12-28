// What the bench's queue says: the groups its rows go in, how a page joins the rows read, which
// ticket is open beside it, the positions of its switch, which filters are in force and what is left
// without each, what an empty queue says, and the words of a row for its time, in English and in
// Italian.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { TicketDetail, TicketState, TicketSummary } from './api/client'
import {
  atRiskPressed, changedGroup, chooseOpen, emptyGroupWords, emptyWords, filtersInForce, groupRows, isLongWait, isOnSwitch, placeOf, rowWhen, step, switchChoices, ticketsPut, turnWords, waitWords, whenWords,
  withoutBarFilters, withPage, withTicket, type Group, type Place, type Readings,
} from './queue'
import { parseRoute, ticketsHref, type TicketFilters } from './route'
import type { Catalog } from './i18n/catalog'
import en from './i18n/locales/en.json'
import italian from './i18n/locales/it.json'
import { createI18n } from './i18n/translate'

// A browser that names no language, so that each language formats in its default variant (en-GB
// for English) whatever the machine running the tests speaks.
beforeEach(() => {
  vi.stubGlobal('navigator', { languages: [], language: '' })
})
afterEach(() => {
  vi.unstubAllGlobals()
})

/** The words of each language, as the UI reads them. */
const words = () => ({
  en: createI18n({ locale: 'en', catalog: en as Catalog }, () => {}).t,
  it: createI18n({ locale: 'it', catalog: italian as Catalog }, () => {}).t,
})

/** The filters an address of the list asks for. */
function parseFilters(search: string): TicketFilters {
  const route = parseRoute(search ? `#/tickets?${search}` : '#/tickets')
  if (route.view !== 'tickets') throw new Error('not the list')
  return route.filters
}

const second = 1000
const minute = 60 * second
const hour = 60 * minute
const day = 24 * hour

/** An instant by the calendar of the machine running the tests, as the browser's is the agent's. */
const local = (year: number, month: number, date: number, hours = 0, minutes = 0) =>
  new Date(year, month - 1, date, hours, minutes).toISOString()

const now = Date.parse(local(2026, 12, 9, 13, 30))
/** The instant `ms` before now. */
const ago = (ms: number) => new Date(now - ms).toISOString()

describe('how long a wait has lasted', () => {
  it.each([
    ['one that has just begun', 0, 'less than 1 min', 'meno di 1 min'],
    ['59 seconds', 59 * second, 'less than 1 min', 'meno di 1 min'],
    ['a minute', minute, '1 min', '1 min'],
    ['12 minutes and a half', 12 * minute + 30 * second, '12 min', '12 min'],
    ['a second less than an hour', hour - second, '59 min', '59 min'],
    ['an hour', hour, '1 h', '1 h'],
    ['an hour and 5 minutes', hour + 5 * minute, '1 h 05', '1 h 05'],
    ['2 hours and 10 minutes', 2 * hour + 10 * minute, '2 h 10', '2 h 10'],
    ['a minute less than a day', day - minute, '23 h 59', '23 h 59'],
    ['a day', day, '1 day', '1 giorno'],
    ['a day and 23 hours', day + 23 * hour, '1 day', '1 giorno'],
    ['3 days', 3 * day, '3 days', '3 giorni'],
    ['400 days', 400 * day, '400 days', '400 giorni'],
  ])('%s reads %s and %s', (_, ms, english, inItalian) => {
    const t = words()
    expect(waitWords(ago(ms), now, t.en)).toBe(english)
    expect(waitWords(ago(ms), now, t.it)).toBe(inItalian)
  })

  it('has just begun when it begins after now, as by a clock running ahead', () => {
    const t = words()
    expect(waitWords(ago(-5 * minute), now, t.en)).toBe('less than 1 min')
    expect(waitWords(ago(-5 * minute), now, t.it)).toBe('meno di 1 min')
  })

  it('asks for attention past 2 hours', () => {
    expect(isLongWait(row(1, 'open', 2 * hour), now)).toBe(false)
    expect(isLongWait(row(1, 'open', 2 * hour + second), now)).toBe(true)
    expect(isLongWait(row(1, 'open', -day), now)).toBe(false)
    // Only an open ticket waits for the help desk.
    expect(isLongWait(row(1, 'waiting', day), now)).toBe(false)
  })
})

describe('when a ticket was resolved', () => {
  it.each([
    ['earlier today', local(2026, 12, 9, 8, 32), 'today, 08:32', 'oggi, 08:32'],
    ['just after midnight today', local(2026, 12, 9, 0, 5), 'today, 00:05', 'oggi, 00:05'],
    ['a minute before midnight yesterday', local(2026, 12, 8, 23, 59), 'yesterday', 'ieri'],
    ['just after midnight yesterday', local(2026, 12, 8, 0, 1), 'yesterday', 'ieri'],
    ['two days ago', local(2026, 12, 7, 23, 59), '7 Dec', '7 dic'],
    ['last year', local(2025, 12, 31, 23, 59), '31/12/2025', '31/12/25'],
  ])('%s reads %s and %s', (_, at, english, inItalian) => {
    const t = words()
    expect(whenWords(at, now, 'en', t.en)).toBe(english)
    expect(whenWords(at, now, 'it', t.it)).toBe(inItalian)
  })

  it('reads yesterday on the first day of a month and of a year', () => {
    const t = words()
    const newYear = Date.parse(local(2027, 1, 1, 9))
    expect(whenWords(local(2026, 12, 31, 18), newYear, 'en', t.en)).toBe('yesterday')
    expect(whenWords(local(2026, 12, 31, 18), newYear, 'it', t.it)).toBe('ieri')
  })
})

/** A row of the list, of the ticket `number`, in `state` since `ms` before now. */
const row = (number: number, state: TicketState, ms = 0): TicketSummary => ({
  id: `id-${number}`,
  number,
  title: `Ticket ${number}`,
  state,
  priority: 'normal',
  customer_name: 'Brightfield',
  requester_departed: false,
  origin: 'mail',
  asset_problem: false,
  sites: [],
  deadlines: [],
  created_at: ago(30 * day),
  turn_since: ago(ms),
  updated_at: ago(ms),
})

const numbers = (rows: TicketSummary[]) => rows.map((r) => r.number)
/** Each group with the numbers of its rows and the state it reads on. */
const shape = (readings: Readings, states: TicketState[]) =>
  groupRows(readings, states, now).map((g) => [g.name, numbers(g.rows), g.more])

const notClosed: TicketState[] = ['open', 'waiting', 'resolved']
const all: TicketState[] = ['open', 'waiting', 'resolved', 'closed']

describe('the groups of the queue', () => {
  it('are the open tickets, the waiting ones and those resolved lately, in the order read', () => {
    const readings: Readings = {
      open: { rows: [row(3, 'open', 3 * hour), row(1, 'open', hour)], next: null },
      waiting: { rows: [row(4, 'waiting', 2 * day)], next: null },
      resolved: { rows: [row(5, 'resolved', hour), row(2, 'resolved', 3 * day)], next: null },
    }
    expect(shape(readings, notClosed)).toEqual([
      ['open', [3, 1], null],
      ['waiting', [4], null],
      ['resolved', [5, 2], null],
    ])
  })

  it('are there for every state asked for, also empty and before anything is read', () => {
    expect(shape({}, notClosed)).toEqual([['open', [], null], ['waiting', [], null], ['resolved', [], null]])
    expect(shape({}, all).map(([name]) => name)).toEqual(['open', 'waiting', 'resolved', 'earlier'])
    expect(shape({}, ['waiting'])).toEqual([['waiting', [], null]])
    expect(shape({ open: { rows: [row(1, 'open')], next: null } }, ['closed'])).toEqual([['earlier', [], null]])
  })

  it('read on through their own state while it has a page more', () => {
    const readings: Readings = {
      open: { rows: [row(1, 'open')], next: 'o' },
      waiting: { rows: [row(2, 'waiting')], next: null },
      resolved: { rows: [row(3, 'resolved', day)], next: 'r' },
    }
    expect(shape(readings, notClosed)).toEqual([
      ['open', [1], 'open'],
      ['waiting', [2], null],
      ['resolved', [3], 'resolved'],
    ])
  })

  it('leave out a ticket resolved more than 7 days ago, and read no further for the last 7 days', () => {
    const readings: Readings = {
      resolved: {
        rows: [row(1, 'resolved', 7 * day), row(2, 'resolved', 7 * day + second), row(3, 'resolved', 30 * day)],
        next: 'r',
      },
    }
    expect(shape(readings, notClosed)).toEqual([
      ['open', [], null],
      ['waiting', [], null],
      ['resolved', [1], null],
    ])
  })

  it('show the tickets resolved earlier and the closed ones in a group under the others when closed ones are asked for', () => {
    const readings: Readings = {
      open: { rows: [], next: null },
      waiting: { rows: [], next: null },
      resolved: { rows: [row(1, 'resolved', day), row(2, 'resolved', 8 * day)], next: 'r' },
      closed: { rows: [row(3, 'closed', day), row(4, 'closed', 90 * day)], next: 'c' },
    }
    expect(shape(readings, all)).toEqual([
      ['open', [], null],
      ['waiting', [], null],
      ['resolved', [1], null],
      // The earlier resolved ones are read to their end before the closed ones show, so that a
      // page more always brings its rows in at the group's end.
      ['earlier', [2], 'resolved'],
    ])
    readings.resolved!.next = null
    expect(shape(readings, all)[3]).toEqual(['earlier', [2, 3, 4], 'closed'])
    readings.closed!.next = null
    expect(shape(readings, all)[3]).toEqual(['earlier', [2, 3, 4], null])
  })

  it('leave the group under the others out until the tickets resolved in the last 7 days are all read', () => {
    const readings: Readings = {
      resolved: { rows: [row(1, 'resolved', day)], next: 'r' },
      closed: { rows: [row(2, 'closed', day)], next: 'c' },
    }
    expect(shape(readings, ['resolved', 'closed'])).toEqual([['resolved', [1], 'resolved']])
    readings.resolved!.next = null
    expect(shape(readings, ['resolved', 'closed'])).toEqual([
      ['resolved', [1], null],
      ['earlier', [2], 'closed'],
    ])
  })

  it('show the tickets resolved earlier when the state filter asks for resolved tickets by name', () => {
    const readings: Readings = {
      open: { rows: [row(4, 'open')], next: null },
      resolved: { rows: [row(1, 'resolved', day), row(2, 'resolved', 8 * day), row(3, 'resolved', 40 * day)], next: 'r' },
    }
    expect(shape(readings, ['resolved'])).toEqual([['resolved', [1], null], ['earlier', [2, 3], 'resolved']])
    expect(shape(readings, ['open', 'resolved'])).toEqual([
      ['open', [4], null],
      ['resolved', [1], null],
      ['earlier', [2, 3], 'resolved'],
    ])
    // The states of the list as it opens are no filter: the earlier ones stay out.
    expect(shape(readings, notClosed).map(([name]) => name)).toEqual(['open', 'waiting', 'resolved'])
    // None resolved earlier, and all read: the group says so.
    expect(shape({ resolved: { rows: [row(1, 'resolved', day)], next: null } }, ['resolved']))
      .toEqual([['resolved', [1], null], ['earlier', [], null]])
  })

  it('show closed tickets alone when only they are asked for', () => {
    const readings: Readings = { closed: { rows: [row(2, 'closed', 40 * day)], next: null } }
    expect(shape(readings, ['closed'])).toEqual([['earlier', [2], null]])
  })
})

describe('a page more of rows', () => {
  it('follows the rows read', () => {
    expect(numbers(withPage([row(1, 'open'), row(2, 'open')], [row(3, 'open')]))).toEqual([1, 2, 3])
    expect(numbers(withPage([], [row(1, 'open')]))).toEqual([1])
  })

  it('gives a ticket that comes again its new place and what the page says of it', () => {
    const again = { ...row(1, 'open'), title: 'Changed since' }
    const rows = withPage([row(1, 'open'), row(2, 'open')], [row(3, 'open'), again])
    expect(numbers(rows)).toEqual([2, 3, 1])
    expect(rows[2].title).toBe('Changed since')
  })
})

describe('what a row says of its time', () => {
  const at = (state: TicketState, since: string): TicketSummary => ({ ...row(1, state), turn_since: since })
  it.each([
    ['an open ticket says for how long it has waited', at('open', ago(2 * hour + 10 * minute)), 'for 2 h 10', 'da 2 h 10'],
    ['a waiting one since when, today', at('waiting', local(2026, 12, 9, 8, 32)), 'since today, 08:32', 'in attesa da: oggi, 08:32'],
    ['a waiting one since the day before', at('waiting', local(2026, 12, 8, 17)), 'since yesterday', 'in attesa da: ieri'],
    ['a waiting one since a date', at('waiting', local(2026, 12, 2, 17)), 'since 2 Dec', 'in attesa da: 2 dic'],
    // Days whose number begins with a vowel in Italian: the words take no article that would change.
    ['a waiting one since the 8th', at('waiting', local(2026, 11, 8, 17)), 'since 8 Nov', 'in attesa da: 8 nov'],
    ['a waiting one since the 11th', at('waiting', local(2026, 11, 11, 17)), 'since 11 Nov', 'in attesa da: 11 nov'],
    ['a waiting one since a date of another year', at('waiting', local(2025, 6, 14, 9)), 'since 14/06/2025', 'in attesa da: 14/06/25'],
    ['a resolved one when it was resolved', at('resolved', local(2026, 12, 7, 9)), 'resolved 7 Dec', 'risolto: 7 dic'],
    ['a closed one when it was closed', at('closed', local(2026, 12, 8, 9)), 'closed yesterday', 'chiuso: ieri'],
  ])('%s', (_, ticket, english, inItalian) => {
    const t = words()
    expect(rowWhen(ticket, now, 'en', t.en)).toBe(english)
    expect(rowWhen(ticket, now, 'it', t.it)).toBe(inItalian)
  })
})

describe("what the open ticket's band says of its turn", () => {
  const { en: english, it: inItalian } = words()
  it.each([
    ['open', ago(2 * hour + 10 * minute), 'Waiting for the help desk for 2 h 10', "Il ticket aspetta l'help desk da 2 h 10"],
    ['open', ago(0), 'Waiting for the help desk for less than 1 min', "Il ticket aspetta l'help desk da meno di 1 min"],
    ['waiting', local(2026, 12, 8, 17), 'The help desk has been waiting since yesterday', "L'help desk è in attesa da: ieri"],
    ['waiting', local(2026, 11, 8, 17), 'The help desk has been waiting since 8 Nov', "L'help desk è in attesa da: 8 nov"],
    ['resolved', local(2026, 12, 9, 8, 32), 'Resolved today, 08:32', 'Risolto: oggi, 08:32'],
    ['closed', local(2025, 6, 14, 9), 'Closed 14/06/2025', 'Chiuso: 14/06/25'],
  ] as const)('%s since %s', (state, since, inEnglish, italianWords) => {
    const ticket = { state, turn_since: since }
    const en = turnWords(ticket, now, 'en', english)
    expect(english(en.key, { time: en.time })).toBe(inEnglish)
    const it = turnWords(ticket, now, 'it', inItalian)
    expect(inItalian(it.key, { time: it.time })).toBe(italianWords)
  })

  it.each(['open', 'waiting', 'resolved', 'closed'] as const)('names the same time as the row of a ticket that is %s', (state) => {
    for (const ms of [0, 5 * minute, 3 * hour, 26 * hour, 40 * day]) {
      const ticket = row(1, state, ms)
      expect(rowWhen(ticket, now, 'en', english)).toContain(turnWords(ticket, now, 'en', english).time)
    }
  })
})

/** The facts of `ticket`'s own page that its row shows too. */
const page = (ticket: TicketSummary, more: Partial<TicketDetail> = {}) => ({
  ...ticket, customer: { id: 'c', name: ticket.customer_name, is_help_desk: false }, ...more,
}) as TicketDetail

describe('the open ticket as its page has just read it, on the queue', () => {
  const readings: Readings = {
    open: { rows: [row(3, 'open', 3 * hour), row(1, 'open', hour)], next: null },
    waiting: { rows: [row(4, 'waiting', 2 * day)], next: 'w' },
    resolved: { rows: [row(5, 'resolved', hour), row(2, 'resolved', 3 * day)], next: 'r' },
  }
  const places = (after: Readings) => Object.fromEntries(
    Object.entries(after).map(([state, reading]) => [state, numbers(reading.rows)]))

  it('takes its new priority and assignee in its place', () => {
    const changed = page(row(3, 'open', 3 * hour), { priority: 'urgent', assignee: { id: 'a', name: 'Marco Reyes' } })
    const after = withTicket(readings, changed)
    expect(places(after)).toEqual({ open: [3, 1], waiting: [4], resolved: [5, 2] })
    expect(after.open?.rows[0]).toMatchObject({ priority: 'urgent', assignee_name: 'Marco Reyes' })
    expect(after.open?.next).toBe(null)
  })

  it('takes what it waits for now, and loses it when it waits no longer', () => {
    const agreed = page(row(4, 'waiting', 2 * day), { waiting_reason: 'agreed_intervention', agreed_date: '2026-12-14' })
    const waiting = withTicket(readings, agreed)
    expect(waiting.waiting?.rows[0]).toMatchObject({ waiting_reason: 'agreed_intervention', agreed_date: '2026-12-14' })
    const open = withTicket(waiting, page(row(4, 'open'), { waiting_reason: null, agreed_date: null }))
    expect(open.open?.rows.at(-1)).toMatchObject({ number: 4, waiting_reason: null, agreed_date: null })
  })

  it('takes its deadlines and its SLA as they are now', () => {
    const times = { first_response: null, solution: { amount: 4, unit: 'hours' as const }, at_all_hours: false }
    const sla = { id: 's', name: 'Standard', version: 2, times }
    const deadlines = [{ kind: 'solution' as const, state: 'running' as const, due_at: ago(-4 * hour), nearest: true }]
    expect(withTicket(readings, page(row(3, 'open', 3 * hour), { sla, deadlines })).open?.rows[0]).toMatchObject({ sla, deadlines })
  })

  it('loses the assignee it no longer has', () => {
    const held: Readings = { open: { rows: [{ ...row(3, 'open'), assignee_name: 'Marco Reyes' }], next: null } }
    expect(withTicket(held, page(row(3, 'open'))).open?.rows[0].assignee_name).toBe(null)
  })

  it('goes to the group of its new state, in the order of the list', () => {
    expect(places(withTicket(readings, page(row(3, 'resolved'))))).toEqual({ open: [1], waiting: [4], resolved: [3, 5, 2] })
    expect(places(withTicket(readings, page(row(5, 'open'))))).toEqual({ open: [3, 1, 5], waiting: [4], resolved: [2] })
  })

  it('goes on in its group when its turn starts anew', () => {
    expect(places(withTicket(readings, page(row(3, 'open', minute)))).open).toEqual([1, 3])
  })

  it('leaves the queue where its new place is not read, or not asked for', () => {
    // Last of a group with more to read: the pages between are not there yet.
    expect(places(withTicket(readings, page(row(3, 'waiting'))))).toEqual({ open: [1], waiting: [4], resolved: [5, 2] })
    expect(places(withTicket(readings, page(row(3, 'closed'))))).toEqual({ open: [1], waiting: [4], resolved: [5, 2] })
  })

  describe('among the waiting ones, by the date agreed that has passed', () => {
    const agreed = (number: number, ms: number, agreed_date: string, reached: 'today' | 'passed' | null = 'passed') =>
      ({ ...row(number, 'waiting', ms), waiting_reason: 'agreed_intervention' as const, agreed_date, agreed_date_reached: reached })
    const waiting = (...rows: TicketSummary[]): Readings => ({ waiting: { rows, next: null } })
    const held = waiting(
      agreed(1, hour, '2026-12-03'), agreed(2, 3 * hour, '2026-12-05'), agreed(3, 2 * hour, '2026-12-05'),
      row(4, 'waiting', 2 * day), agreed(5, day, '2026-12-09', 'today'), row(6, 'waiting', minute))
    const after = (ticket: TicketSummary, more: Partial<TicketDetail> = {}) =>
      numbers(withTicket(held, page(ticket, more)).waiting!.rows)

    it('goes first once its date has passed, the earliest date first, then the longest wait', () => {
      expect(after(agreed(5, day, '2026-12-08'))).toEqual([1, 2, 3, 5, 4, 6])
      expect(after(agreed(5, day, '2026-12-05'))).toEqual([1, 5, 2, 3, 4, 6])
      expect(after(agreed(5, day, '2026-12-01'))).toEqual([5, 1, 2, 3, 4, 6])
    })

    it('goes among the others by its wait with a later date or another reason', () => {
      expect(after(agreed(2, 3 * hour, '2026-12-20', null))).toEqual([1, 3, 4, 5, 2, 6])
      expect(after(row(1, 'waiting', hour))).toEqual([2, 3, 4, 5, 1, 6])
    })

    it('stays where it is while the date that passed is the same, and says what else changed', () => {
      expect(after(agreed(2, 3 * hour, '2026-12-05'), { priority: 'high' })).toEqual([1, 2, 3, 4, 5, 6])
      const today = withTicket(held, page(agreed(5, day, '2026-12-09', null)))
      expect(today.waiting!.rows[4]).toMatchObject({ number: 5, agreed_date_reached: null })
    })

    it('leaves the agent, for the next and the previous ticket, where they were working', () => {
      const groups = (readings: Readings) => groupRows(readings, ['waiting'], now)
      const place = placeOf(groups(held), 1, null)
      const moved = groups(withTicket(held, page(row(1, 'waiting', hour))))
      expect(step(moved, 1, placeOf(moved, 1, place), 1)).toMatchObject({ open: { number: 2 } })
    })
  })

  it('stays last in a group with more to read while its turn is the same', () => {
    expect(places(withTicket(readings, page(row(4, 'waiting', 2 * day), { priority: 'high' }))).waiting).toEqual([4])
  })

  it('takes back a row that an answer asked for before the change brought', () => {
    // The ticket was resolved a moment ago; the queue's reading, begun before, still has it open.
    const resolved = page(row(3, 'resolved'))
    const late: Readings = { ...readings, open: { rows: [row(3, 'open', 3 * hour), row(1, 'open', hour)], next: null } }
    expect(places(withTicket(late, resolved))).toEqual({ open: [1], waiting: [4], resolved: [3, 5, 2] })
    // Each state is read by itself: one answer can have it before the change and another after it.
    const both: Readings = { ...late, resolved: { rows: [row(3, 'resolved'), row(5, 'resolved', hour), row(2, 'resolved', 3 * day)], next: 'r' } }
    expect(places(withTicket(both, resolved))).toEqual({ open: [1], waiting: [4], resolved: [3, 5, 2] })
  })

  it('leaves a row that changed after the page was read', () => {
    const newer: Readings = { open: { rows: [], next: null }, waiting: { rows: [row(3, 'waiting', minute)], next: null } }
    expect(withTicket(newer, page(row(3, 'open', 3 * hour)))).toBe(newer)
  })

  it('changes nothing when the queue has no row for it, or the same one', () => {
    expect(withTicket(readings, page(row(9, 'open')))).toBe(readings)
    const shown = withTicket(readings, page(row(3, 'open', 3 * hour), { priority: 'high' }))
    expect(withTicket(shown, page(row(3, 'open', 3 * hour), { priority: 'high' }))).toBe(shown)
  })
})

describe('the tickets read while the queue is being read', () => {
  const answer = (): Readings => ({
    open: { rows: [row(3, 'open', 3 * hour), row(1, 'open', hour)], next: null }, resolved: { rows: [], next: null },
  })

  it('all go on the answer, so that one resolved stays so when another is opened at once', () => {
    const tickets = ticketsPut()
    tickets.asked()
    tickets.put(page(row(3, 'resolved')))
    tickets.put(page(row(1, 'open', hour)))
    const after = tickets.on(answer())
    expect([numbers(after.open?.rows ?? []), numbers(after.resolved?.rows ?? [])]).toEqual([[1], [3]])
  })

  it('go on no answer asked for later, which may know more though the ticket did not change', () => {
    const tickets = ticketsPut()
    tickets.asked()
    tickets.put(page(row(3, 'open', 3 * hour)))
    tickets.on(answer())
    tickets.asked()
    const moved: Readings = { open: { rows: [{ ...row(3, 'open', 3 * hour), sites: [{ id: 's', name: 'Depot' }] }], next: null } }
    expect(tickets.on(moved)).toBe(moved)
  })
})

describe('the ticket open beside the queue', () => {
  const nothing = { ticket: null, chosenFor: null }
  it("is the one a ticket's address asks for, whatever the queue says", () => {
    expect(chooseOpen(nothing, 7, '#/tickets', undefined)).toEqual({ ticket: 7, chosenFor: null })
    expect(chooseOpen({ ticket: 3, chosenFor: '#/tickets' }, 7, '#/tickets', 3)).toEqual({ ticket: 7, chosenFor: null })
  })

  it("is the first row when the queue answers the list's address, and stays whatever is read since", () => {
    // Until the queue answers, the ticket open before stays.
    const before = { ticket: 7, chosenFor: null }
    expect(chooseOpen(before, null, '#/tickets', undefined)).toBe(before)
    const chosen = chooseOpen(before, null, '#/tickets', 3)
    expect(chosen).toEqual({ ticket: 3, chosenFor: '#/tickets' })
    // A refresh that puts another ticket first, or leaves the queue empty, moves nothing.
    expect(chooseOpen(chosen, null, '#/tickets', 9)).toBe(chosen)
    expect(chooseOpen(chosen, null, '#/tickets', null)).toBe(chosen)
  })

  it('is chosen anew for other filters, and coming back from a ticket', () => {
    const chosen = { ticket: 3, chosenFor: '#/tickets' }
    expect(chooseOpen(chosen, null, '#/tickets?assignee=me', 5)).toEqual({ ticket: 5, chosenFor: '#/tickets?assignee=me' })
    const onTicket = chooseOpen(chosen, 3, '#/tickets', 5)
    expect(chooseOpen(onTicket, null, '#/tickets', 5)).toEqual({ ticket: 5, chosenFor: '#/tickets' })
  })

  it('is none while the queue is empty, and then the first ticket to come', () => {
    const empty = chooseOpen({ ticket: 7, chosenFor: null }, null, '#/tickets', null)
    expect(empty).toEqual(nothing)
    expect(chooseOpen(empty, null, '#/tickets', null)).toBe(empty)
    expect(chooseOpen(empty, null, '#/tickets', 4)).toEqual({ ticket: 4, chosenFor: '#/tickets' })
  })
})

describe("the bench's switch", () => {
  it('picks the agent, nobody or anyone; another agent comes only from an address', () => {
    expect([...switchChoices]).toEqual(['me', 'none', ''])
    expect(switchChoices.every(isOnSwitch)).toBe(true)
    expect(isOnSwitch('a1')).toBe(false)
  })
})

describe("the filter bar's filters", () => {
  const none = parseFilters('')
  /** The filters in force for an address, by name. */
  const named = (search: string) => filtersInForce(parseFilters(search)).map(({ name }) => name)
  /** The address of the list once the filter `name` is removed from the one asked for. */
  const without = (search: string, name: string) => {
    const filter = filtersInForce(parseFilters(search)).find((filter) => filter.name === name)
    return filter && ticketsHref(filter.without)
  }

  it('are not in force for the list as it opens, whoever its tickets are switched to', () => {
    expect(named('')).toEqual([])
    expect(named('assignee=me')).toEqual([])
    expect(named('assignee=none')).toEqual([])
  })

  it('are in force one by one, in the order of the bar', () => {
    expect(named('state=all')).toEqual(['states'])
    expect(named('state=all&customer=c1&site=s1&q=printer&assignee=none')).toEqual(['states', 'customer', 'site', 'q'])
    expect(named('assignee=a1&topic=t1&asset=x1')).toEqual(['assignee', 'asset', 'topic'])
    expect(named('at_risk=true&assignee=a1&state=all')).toEqual(['states', 'atRisk', 'assignee'])
  })

  it('are removed alone, the others and the switch staying as they are', () => {
    const asked = 'state=all&assignee=me&customer=c1&q=printer'
    expect(without(asked, 'states')).toBe('#/tickets?assignee=me&customer=c1&q=printer')
    expect(without(asked, 'q')).toBe('#/tickets?state=all&assignee=me&customer=c1')
    expect(without('asset=x1', 'asset')).toBe('#/tickets')
    expect(without('at_risk=true&assignee=me', 'atRisk')).toBe('#/tickets?assignee=me')
    expect(without('assignee=a1&topic=t1', 'assignee')).toBe('#/tickets?topic=t1')
  })

  it('lose the site with its customer, and not the customer with the site', () => {
    expect(without('customer=c1&site=s1', 'customer')).toBe('#/tickets')
    expect(without('customer=c1&site=s1', 'site')).toBe('#/tickets?customer=c1')
  })

  it('go without moving the switch, and with the agent an address asked for', () => {
    expect(withoutBarFilters(parseFilters('state=all&customer=c1&assignee=none'))).toEqual({ ...none, assignee: 'none' })
    expect(withoutBarFilters(parseFilters('assignee=a1&q=printer&at_risk=true'))).toEqual(none)
  })
})

describe('the box of the tickets at risk, pressed', () => {
  const pressed = (search: string) => ticketsHref(atRiskPressed(parseFilters(search)))

  it.each(['', 'assignee=me', 'state=all&assignee=a1&customer=c1&site=s1&asset=x1&topic=t1&q=printer'])(
    "asks for everyone's, in place of what is in force: %s", (search) => {
      expect(pressed(search)).toBe('#/tickets?at_risk=true')
    })

  it('removes that filter alone when pressed again, and keeps those added since', () => {
    expect(pressed('at_risk=true')).toBe('#/tickets')
    const others = 'state=all&assignee=me&customer=c1&site=s1&asset=x1&topic=t1'
    expect(pressed(`${others}&at_risk=true&q=printer`)).toBe(`#/tickets?${others}&q=printer`)
  })
})

describe('what an empty queue says', () => {
  const says = (search: string) => {
    const { en, it } = words()
    return [emptyWords(parseFilters(search), en), emptyWords(parseFilters(search), it)]
  }

  it('is where to go next, for each position of the switch', () => {
    expect(says('assignee=me')).toEqual([
      'You have no tickets to work on. Take one from Unassigned.',
      'Non hai ticket da seguire. Prendine uno da Non assegnati.',
    ])
    // Not that every ticket is assigned: one closed may not be, and there may be none at all.
    expect(says('assignee=none')).toEqual([
      "No unassigned tickets to work on. Look for the assigned ones under Everyone's.",
      'Nessun ticket non assegnato da seguire. Cerca quelli assegnati in Tutti.',
    ])
    expect(says('')).toEqual([
      'No tickets to work on. New ones show here as they arrive; for past ones, pick All as the state in Filters.',
      'Nessun ticket da seguire. I nuovi compaiono qui quando arrivano; per quelli passati scegli Tutti come stato in Filtri.',
    ])
  })

  it('does not send to the closed tickets from those at risk, which none of them is', () => {
    expect(says('at_risk=true')).toEqual([
      'No tickets match these filters. Remove one to see more.',
      'Nessun ticket corrisponde a questi filtri. Togline uno per vederne altri.',
    ])
    expect(says('at_risk=true&assignee=me')[0])
      .toBe("None of your tickets match these filters. Remove one, or look under Everyone's.")
  })

  it('is not to remove a filter when the closed tickets are asked for too, and nothing else', () => {
    expect(says('state=all&assignee=me')).toEqual([
      'You have no tickets, not even closed ones. Take one from Unassigned.',
      'Non hai ticket, nemmeno chiusi. Prendine uno da Non assegnati.',
    ])
    expect(says('state=all&assignee=none')).toEqual([
      "No unassigned tickets, not even closed ones. Look for the assigned ones under Everyone's.",
      'Nessun ticket non assegnato, nemmeno chiuso. Cerca quelli assegnati in Tutti.',
    ])
    expect(says('state=all')).toEqual([
      'No tickets, not even closed ones. New ones show here as they arrive.',
      'Nessun ticket, nemmeno chiuso. I nuovi compaiono qui quando arrivano.',
    ])
  })

  it('is to pick other states when an address asks for some of them only', () => {
    for (const asked of ['state=closed', 'state=open,waiting', 'state=closed&assignee=me', 'state=closed&assignee=none']) {
      expect(says(asked)).toEqual([
        'No tickets match the state filter. Change it in Filters.',
        'Nessun ticket corrisponde al filtro dello stato. Cambialo in Filtri.',
      ])
    }
  })

  it('is to remove a filter, or to look among more tickets, when others are in force', () => {
    expect(says('state=all&assignee=me&customer=c1')).toEqual([
      "None of your tickets match these filters. Remove one, or look under Everyone's.",
      'Nessuno dei tuoi ticket corrisponde a questi filtri. Togline uno, o guarda in Tutti.',
    ])
    expect(says('state=all&assignee=none&q=printer')).toEqual([
      "No unassigned tickets match these filters. Remove one, or look under Everyone's.",
      'Nessun ticket non assegnato corrisponde a questi filtri. Togline uno, o guarda in Tutti.',
    ])
    expect(says('state=all&asset=x1')).toEqual([
      'No tickets match these filters. Remove one to see more.',
      'Nessun ticket corrisponde a questi filtri. Togline uno per vederne altri.',
    ])
  })

  it('names the closed tickets where the filters leave them out, whoever its tickets are switched to', () => {
    const closed = [
      ' To see closed ones too, pick All as the state in Filters.',
      ' Per vedere anche i chiusi scegli Tutti come stato in Filtri.',
    ]
    for (const asked of ['customer=c1', 'assignee=me&customer=c1', 'assignee=none&customer=c1']) {
      expect(says(asked)).toEqual(says(`state=all&${asked}`).map((words, language) => words + closed[language]))
    }
  })
})

describe('the row the keys go to', () => {
  const inGroups = (open: number[], waiting: number[], resolved: number[]): Group[] => [
    { name: 'open', rows: open.map((number) => row(number, 'open')), more: null },
    { name: 'waiting', rows: waiting.map((number) => row(number, 'waiting')), more: null },
    { name: 'resolved', rows: resolved.map((number) => row(number, 'resolved')), more: null },
  ]
  const groups = inGroups([1, 2], [], [3, 4])
  /** The ticket gone to, or what is read on first, from `ticket`, whose row was seen in each of `seen` in turn. */
  const goes = (ticket: number | null, by: 1 | -1, ...seen: Group[][]) => {
    const place = seen.reduce<Place | null>((held, queue) => placeOf(queue, ticket, held), null)
    const to = step(seen[seen.length - 1], ticket, place, by)
    return to && ('open' in to ? to.open.number : to.read)
  }

  it('is the one after or before the open ticket, across groups and over an empty one', () => {
    expect(goes(1, 1, groups)).toBe(2)
    expect(goes(2, 1, groups)).toBe(3)
    expect(goes(3, -1, groups)).toBe(2)
  })

  it('is none past the ends', () => {
    expect(goes(4, 1, groups)).toBeNull()
    expect(goes(1, -1, groups)).toBeNull()
    expect(goes(null, 1, [])).toBeNull()
  })

  it('waits for the rest of a group that is not read whole, rather than going over it', () => {
    const partly = (queue: Group[]) => queue.map((group) => (group.name === 'open' ? { ...group, more: 'open' as const } : group))
    expect(goes(1, 1, partly(groups))).toBe(2)
    expect(goes(2, 1, partly(groups))).toBe('open')
    expect(goes(3, -1, partly(groups))).toBe(2)
    // The last one read, resolved since.
    expect(goes(2, 1, partly(groups), partly(inGroups([1], [], [2, 3, 4])))).toBe('open')
  })

  it('is the first one down when the open ticket never had a row, and none up', () => {
    expect(goes(9, 1, groups)).toBe(1)
    expect(goes(null, 1, groups)).toBe(1)
    expect(goes(9, -1, groups)).toBeNull()
  })

  it('goes on from where the open ticket was, once it left the queue', () => {
    const before = inGroups([1, 9, 2], [], [3, 4])
    expect(goes(9, 1, before, groups)).toBe(2)
    expect(goes(9, -1, before, groups)).toBe(1)
    expect(goes(9, -1, inGroups([9, 1, 2], [], []), groups)).toBeNull()
    // It was the last of all: nothing is after it.
    expect(goes(9, 1, inGroups([1, 2], [], [3, 4, 9]), groups)).toBeNull()
    expect(goes(9, -1, inGroups([1, 2], [], [3, 4, 9]), groups)).toBe(4)
  })

  it('goes on from where the open ticket was, once it went to another group', () => {
    const before = inGroups([1, 2, 5], [], [3, 4])
    const resolved = inGroups([1, 5], [], [2, 3, 4])
    expect(goes(2, 1, before, resolved)).toBe(5)
    expect(goes(2, -1, before, resolved)).toBe(1)
    // From the end of the group: the next group, never the ticket itself.
    expect(goes(5, 1, before, inGroups([1, 2], [], [5, 3, 4]))).toBe(3)
  })

  it('goes on from there also when that was undone, wherever its new turn puts it or if it is not read', () => {
    const before = inGroups([1, 2, 5, 6], [], [3])
    const resolved = inGroups([1, 5, 6], [], [2, 3])
    const undone = inGroups([1, 5, 6, 2], [], [3])
    undone[0].rows[3] = { ...undone[0].rows[3], turn_since: ago(0) }
    before[0].rows[1] = { ...before[0].rows[1], turn_since: ago(hour) }
    for (const now of [undone, inGroups([1, 5, 6], [], [3])]) {
      expect(goes(2, 1, before, resolved, now)).toBe(5)
      expect(goes(2, -1, before, resolved, now)).toBe(1)
    }
  })

  it('goes on between the same rows when others change the queue meanwhile', () => {
    const before = inGroups([1, 2, 3, 5, 6], [], [])
    const resolved = inGroups([1, 2, 5, 6], [], [3])
    expect(goes(3, 1, before, resolved, inGroups([2, 5, 6], [], [1, 3]))).toBe(5)
    expect(goes(3, -1, before, resolved, inGroups([1, 5, 6], [], [2, 3]))).toBe(1)
    expect(goes(3, 1, before, resolved, inGroups([1, 2, 6], [], [5, 3]))).toBe(6)
    // The next one was resolved and reopened: it is now the last.
    const reopened = inGroups([1, 2, 6, 5], [], [3])
    reopened[0].rows[3] = { ...reopened[0].rows[3], turn_since: ago(-minute) }
    expect(goes(3, 1, before, resolved, reopened)).toBe(6)
    // All those after it went, and others came.
    expect(goes(3, 1, before, resolved, inGroups([1, 2, 8], [], [3]))).toBe(8)
  })

  it('follows the open ticket while only the others change', () => {
    expect(goes(5, 1, inGroups([1, 2, 5, 6], [], []), inGroups([2, 5, 6], [], [1]))).toBe(6)
  })

  it('starts anew from another ticket', () => {
    const place = placeOf(groups, 2, null)
    expect(placeOf(groups, 9, place)).toBeNull()
  })
})

describe('the rows that changed group', () => {
  const inGroups = (open: number[], resolved: number[]): Group[] => [
    { name: 'open', rows: open.map((number) => row(number, 'open')), more: null },
    { name: 'resolved', rows: resolved.map((number) => row(number, 'resolved')), more: null },
  ]

  it('are those in another group than before', () => {
    expect(changedGroup(inGroups([1, 2], [3]), inGroups([1], [2, 3]))).toEqual([2])
  })

  it('are none when a row comes, goes or changes place in its group', () => {
    expect(changedGroup(inGroups([1, 2], [3]), inGroups([2, 1, 4], []))).toEqual([])
  })
})

describe('what a group without a ticket says, beside one that has some', () => {
  const says = (search: string, group: Group['name']) => emptyGroupWords(group, parseFilters(search), words().en)

  it('is what brings tickets there, when nothing narrows the queue but the state', () => {
    expect(says('', 'open')).toBe('None: new tickets come here, and those whose requester answers.')
    expect(says('', 'waiting')).toBe('None: tickets come here when their state is Waiting.')
    expect(says('', 'resolved')).toBe('None: tickets stay here for 7 days once resolved.')
    expect(says('state=all', 'earlier')).toBe('None: closed tickets come here, and those resolved more than 7 days ago.')
  })

  it('is whose there are none of, on a position of the switch', () => {
    expect(says('assignee=me', 'open')).toBe('None of yours.')
    expect(says('assignee=none', 'waiting')).toBe('None unassigned.')
  })

  it.each(['customer=c1', 'at_risk=true', 'q=printer', 'assignee=me&topic=t1'])('is that none match, under %s', (search) => {
    for (const group of ['open', 'waiting', 'resolved', 'earlier'] as const) {
      expect(says(search, group)).toBe('None that match these filters.')
    }
  })
})
