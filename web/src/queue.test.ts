// What the bench's queue says: the groups its rows go in, how a page joins the rows read, which
// ticket is open beside it, the count above its groups, the positions of its switch, which filters
// are in force, and the words of a row for its time, in English and in Italian.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { TicketDetail, TicketState, TicketSummary } from './api/client'
import {
  chooseOpen, countsOf, filtersInForce, filtersInForceCount, groupRows, isLongWait, isOnSwitch, rowWhen, switchChoices, ticketsPut, turnWords, waitWords, whenWords,
  withoutBarFilters, withPage, withTicket, type Readings,
} from './queue'
import { parseRoute, type TicketFilters } from './route'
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

describe('the count above the groups', () => {
  it('counts the tickets not closed and, among them, the unassigned ones', () => {
    const tickets = [
      row(1, 'open'), { ...row(2, 'open'), assignee_name: 'Ada Reed' }, row(3, 'waiting'),
      { ...row(4, 'resolved'), assignee_name: 'Ada Reed' }, row(5, 'closed'),
    ]
    expect(countsOf(tickets)).toEqual({ notClosed: 4, unassigned: 2 })
    expect(countsOf([])).toEqual({ notClosed: 0, unassigned: 0 })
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
  it('are not in force for the list as it opens, whoever its tickets are switched to', () => {
    expect(filtersInForce(none)).toBe(false)
    expect(filtersInForce({ ...none, assignee: 'me' })).toBe(false)
    expect(filtersInForce({ ...none, assignee: 'none' })).toBe(false)
  })

  it('are in force with a state, a customer, a search or an agent an address asks for', () => {
    expect(filtersInForce(parseFilters('state=all'))).toBe(true)
    expect(filtersInForce(parseFilters('customer=c1&assignee=me'))).toBe(true)
    expect(filtersInForce(parseFilters('q=printer'))).toBe(true)
    expect(filtersInForce(parseFilters('assignee=a1'))).toBe(true)
  })

  it('are counted one by one', () => {
    expect(filtersInForceCount(none)).toBe(0)
    expect(filtersInForceCount({ ...none, assignee: 'me' })).toBe(0)
    expect(filtersInForceCount(parseFilters('state=all'))).toBe(1)
    expect(filtersInForceCount(parseFilters('state=all&customer=c1&site=s1&q=printer&assignee=none'))).toBe(4)
    expect(filtersInForceCount(parseFilters('assignee=a1&topic=t1&asset=x1'))).toBe(3)
  })

  it('go without moving the switch, and with the agent an address asked for', () => {
    expect(withoutBarFilters(parseFilters('state=all&customer=c1&assignee=none'))).toEqual({ ...none, assignee: 'none' })
    expect(withoutBarFilters(parseFilters('assignee=a1&q=printer'))).toEqual(none)
  })
})
