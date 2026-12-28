// What the open ticket's conversation holds and in which order, and what it says of a change, in
// English and in Italian.
import { describe, expect, it } from 'vitest'
import type { TicketChange, TimelineEntry } from './api/client'
import type { Catalog } from './i18n/catalog'
import en from './i18n/locales/en.json'
import italian from './i18n/locales/it.json'
import { createI18n } from './i18n/translate'
import { changeWords, conversationOf, writtenByRequester, type ShownChange } from './conversationItems'

const english = createI18n({ locale: 'en', catalog: en as Catalog }, () => {}).t
const inItalian = createI18n({ locale: 'it', catalog: italian as Catalog }, () => {}).t

const nora = { kind: 'agent', agent: { id: 'a1', name: 'Nora' } } as const
const note = (id: string, at: string): TimelineEntry => ({
  kind: 'note', id, author_name: 'Nora', body: 'Checked.', by_addon: false, created_at: at,
})
const state = (at: string, old: 'open' | 'waiting', now: 'open' | 'waiting' | 'resolved'): TicketChange => ({
  at, made_by: nora, change: { kind: 'state', old, new: now },
})
const oakmont = { id: 'c2', name: 'Oakmont' }

/** What stands where, as an entry's id or a change's instant. */
const order = (timeline: TimelineEntry[], history: TicketChange[]) =>
  conversationOf(timeline, history).map((item) => (item.kind === 'change' ? item.change.at : item.entry.id))

describe('the conversation of a ticket', () => {
  it('has each change in its place among what was written, the history being newest first', () => {
    const timeline = [note('first', '2026-12-01T09:00:00Z'), note('second', '2026-12-01T11:00:00Z')]
    const history = [state('2026-12-01T12:00:00Z', 'waiting', 'resolved'), state('2026-12-01T10:00:00Z', 'open', 'waiting')]
    expect(order(timeline, history)).toEqual(['first', '2026-12-01T10:00:00Z', 'second', '2026-12-01T12:00:00Z'])
  })

  it('puts a change after the message that made it at the same instant', () => {
    const at = '2026-12-01T09:00:00.25Z'
    // The same instant, though the two are written with other fractions of a second.
    expect(order([note('reply', '2026-12-01T09:00:00.250Z')], [state(at, 'open', 'waiting')])).toEqual(['reply', at])
  })

  it('tells apart instants within one millisecond', () => {
    const change = '2026-12-01T09:00:00.123456Z'
    expect(order([note('later', '2026-12-01T09:00:00.123457Z')], [state(change, 'open', 'waiting')]))
      .toEqual([change, 'later'])
  })

  it('keeps the order two changes of one instant were made in, after the message of that instant', () => {
    const at = '2026-12-01T09:00:00Z'
    const history: TicketChange[] = [
      { at, made_by: nora, change: { kind: 'priority', old: 'low', new: 'high' } },
      { at, made_by: nora, change: { kind: 'customer', old: null, new: oakmont } },
    ]
    const kinds = conversationOf([note('reply', at)], history)
      .map((item) => (item.kind === 'change' ? item.change.change.kind : item.entry.id))
    expect(kinds).toEqual(['reply', 'customer', 'priority'])
  })

  it('has the changes of state, of priority, of customer and of assignee, not those of what a waiting ticket waits for', () => {
    const history: TicketChange[] = [
      { at: '2026-12-01T12:00:00Z', made_by: nora, change: { kind: 'waiting_reason', old: { reason: 'customer' }, new: { reason: 'third_party' } } },
      state('2026-12-01T11:00:00Z', 'open', 'waiting'),
      { at: '2026-12-01T10:00:00Z', made_by: nora, change: { kind: 'priority', old: 'low', new: 'high' } },
      { at: '2026-12-01T09:00:00Z', made_by: nora, change: { kind: 'customer', old: null, new: oakmont } },
      { at: '2026-12-01T08:00:00Z', made_by: nora, change: { kind: 'assignee', old: null, new: nora.agent } },
    ]
    expect(order([], history)).toEqual(['2026-12-01T08:00:00Z', '2026-12-01T09:00:00Z', '2026-12-01T10:00:00Z', '2026-12-01T11:00:00Z'])
  })
})

describe('a change, in one sentence', () => {
  const received = (id: string, from_name: string, from_address: string): TimelineEntry => ({
    kind: 'message', id, direction: 'inbound', from_name, from_address, subject: '', body_text: 'It jams again.',
    created_at: '2026-12-01T09:00:00Z', automatic: false, written_in_portal: false, gave_up: false,
  })
  const ticket = {
    timeline: [
      note('n1', '2026-12-01T08:00:00Z'), received('m1', 'Ines Barlow', 'ines@example.com'),
      received('m2', 'Tom Reed', 'tom@example.com'), received('m3', '', 'desk@example.com'),
    ],
    requester: { addresses: ['ines@example.com'] },
  }
  type MadeBy = TicketChange['made_by']
  const said = (change: ShownChange['change'], made_by: MadeBy, of: Parameters<typeof changeWords>[1] = ticket) =>
    [english, inItalian].map((t) => changeWords({ at: '2026-12-01T09:00:00Z', made_by, change }, of, t))
  const reopened = { kind: 'state', old: 'waiting', new: 'open' } as const
  const addon = (name: string, display_name: string | null): MadeBy => ({ kind: 'addon', addon: name, display_name })
  const message = (message_id: string | null): MadeBy => ({ kind: 'message', message_id })
  const brightfield = { id: 'c1', name: 'Brightfield' }

  it('says the states and the agent who changed them, by name', () => {
    expect(said({ kind: 'state', old: 'resolved', new: 'closed' }, nora)).toEqual([
      'Nora changed the state from Resolved to Closed', 'Nora ha portato il ticket dallo stato Risolto allo stato Chiuso',
    ])
  })

  it('says a change to Waiting alike with a reason and, from before reasons were asked for, without one', () => {
    const words = ['Nora changed the state from Open to Waiting', 'Nora ha portato il ticket dallo stato Aperto allo stato In attesa']
    expect(said({ kind: 'state', old: 'open', new: 'waiting', waiting_reason: 'customer' }, nora)).toEqual(words)
    expect(said({ kind: 'state', old: 'open', new: 'waiting', waiting_reason: null, agreed_date: null }, nora)).toEqual(words)
  })

  it('names an add-on as agents read it everywhere', () => {
    expect(said({ kind: 'state', old: 'open', new: 'resolved' }, addon('zabbix-main', 'Zabbix'))).toEqual([
      'The add-on Zabbix changed the state from Open to Resolved', "L'add-on Zabbix ha portato il ticket dallo stato Aperto allo stato Risolto",
    ])
    expect(said(reopened, addon('monitor', null))[0]).toBe('The add-on Monitor changed the state from Waiting to Open')
  })

  it('says that a message of the requester made the change', () => {
    expect(said(reopened, message('m1'))).toEqual([
      'A message from the requester changed the state from Waiting to Open',
      'Un messaggio del richiedente ha portato il ticket dallo stato In attesa allo stato Aperto',
    ])
  })

  it('names who else wrote the message, by the address without a name, and never calls them the requester', () => {
    expect(said(reopened, message('m2'))).toEqual([
      'A message from Tom Reed changed the state from Waiting to Open',
      'Un messaggio di Tom Reed ha portato il ticket dallo stato In attesa allo stato Aperto',
    ])
    expect(said(reopened, message('m3'))[0]).toBe('A message from desk@example.com changed the state from Waiting to Open')
    // As once the ticket moved to another customer without its requester.
    expect(said(reopened, message('m1'), { ...ticket, requester: null })[0]).toBe('A message from Ines Barlow changed the state from Waiting to Open')
  })

  it('does not say whose message it was when the ticket does not show it, or not yet', () => {
    const words = [
      'A received message changed the state from Waiting to Open',
      'Un messaggio ricevuto ha portato il ticket dallo stato In attesa allo stato Aperto',
    ]
    expect(said(reopened, message(null))).toEqual(words)
    expect(said(reopened, message('later'))).toEqual(words)
  })

  it('says the priorities and the agent who changed them', () => {
    expect(said({ kind: 'priority', old: 'normal', new: 'high' }, nora)).toEqual([
      'Nora changed the priority from Normal to High', 'Nora ha portato il ticket dalla priorità Normale alla priorità Alta',
    ])
  })

  it('says the customers of a move, but no name of one outside the customer access', () => {
    expect(said({ kind: 'customer', old: brightfield, new: oakmont }, nora)).toEqual([
      'Nora moved the ticket from Brightfield to Oakmont', 'Nora ha spostato il ticket dal cliente Brightfield al cliente Oakmont',
    ])
    expect(said({ kind: 'customer', old: brightfield, new: null }, nora)).toEqual([
      'Nora moved the ticket from Brightfield to a customer outside your customer access',
      'Nora ha spostato il ticket dal cliente Brightfield a un cliente fuori dal tuo accesso ai clienti',
    ])
    expect(said({ kind: 'customer', old: null, new: oakmont }, nora)).toEqual([
      'Nora moved the ticket to Oakmont from a customer outside your customer access',
      'Nora ha spostato il ticket al cliente Oakmont da un cliente fuori dal tuo accesso ai clienti',
    ])
    expect(said({ kind: 'customer', old: null, new: null }, nora)).toEqual([
      'Nora moved the ticket between two customers outside your customer access',
      'Nora ha spostato il ticket tra due clienti fuori dal tuo accesso ai clienti',
    ])
  })

  const omar = { id: 'a2', name: 'Omar' }
  const pia = { id: 'a3', name: 'Pia' }
  const nobody: MadeBy = { kind: 'nobody' }
  it.each<[string, typeof omar | null, typeof omar | null, MadeBy, string, string]>([
    ['assigned', null, omar, nora, 'Nora assigned the ticket to Omar', 'Nora ha assegnato il ticket a Omar'],
    ['taken', null, nora.agent, nora, 'Nora took the ticket', 'Nora ha preso in carico il ticket'],
    ['taken from another', omar, nora.agent, nora, 'Nora took the ticket from Omar', 'Nora ha preso in carico il ticket, che era assegnato a Omar'],
    ['passed on by the assignee', nora.agent, omar, nora, 'Nora passed the ticket on to Omar', 'Nora ha passato il ticket a Omar'],
    ['passed on by another', omar, pia, nora, 'Nora passed the ticket on from Omar to Pia', 'Nora ha passato il ticket da Omar a Pia'],
    ['given up', nora.agent, null, nora, 'Nora gave the ticket up: it is no longer assigned to anyone', 'Nora ha lasciato il ticket, che non è più assegnato a nessuno'],
    ['taken off another', omar, null, nora, 'Nora took the ticket away from Omar: it is no longer assigned to anyone', 'Nora ha tolto il ticket a Omar: non è più assegnato a nessuno'],
    ['assigned, by nobody known', null, omar, nobody, 'The ticket was assigned to Omar', 'Il ticket è stato assegnato a Omar'],
    ['passed on, by nobody known', omar, pia, nobody, 'The ticket was passed on from Omar to Pia', 'Il ticket è passato da Omar a Pia'],
    ['left to nobody, by nobody known', omar, null, nobody, 'The ticket is no longer assigned to anyone: it had been assigned to Omar', 'Il ticket non è più assegnato a nessuno: era assegnato a Omar'],
  ])('says that a ticket was %s', (_, old, now, made_by, inEnglish, italianWords) => {
    expect(said({ kind: 'assignee', old, new: now, because: null }, made_by)).toEqual([inEnglish, italianWords])
  })

  it('says why a ticket lost its assignee when nobody asked for that, and who did what caused it', () => {
    const lost = (because: 'agent_deactivated' | 'customer_access_changed' | 'ticket_moved', by: MadeBy) =>
      said({ kind: 'assignee', old: omar, new: null, because }, by)
    expect(lost('agent_deactivated', nora)).toEqual([
      'The ticket is no longer assigned to anyone: Nora deactivated Omar',
      "Il ticket non è più assegnato a nessuno: Nora ha disattivato l'account di Omar",
    ])
    expect(lost('agent_deactivated', nobody)).toEqual([
      'The ticket is no longer assigned to anyone: Omar was deactivated',
      "Il ticket non è più assegnato a nessuno: l'account di Omar è stato disattivato",
    ])
    expect(lost('agent_deactivated', { kind: 'agent', agent: omar })).toEqual([
      'The ticket is no longer assigned to anyone: Omar deactivated their own account',
      'Il ticket non è più assegnato a nessuno: Omar ha disattivato il proprio account',
    ])
    expect(lost('customer_access_changed', nora)).toEqual([
      "The ticket is no longer assigned to anyone: Nora took its customer out of Omar's customer access",
      "Il ticket non è più assegnato a nessuno: Nora ha tolto il cliente del ticket dall'accesso ai clienti di Omar",
    ])
    expect(lost('ticket_moved', nora)).toEqual([
      'The ticket is no longer assigned to anyone: Omar had no access to the customer it moved to',
      'Il ticket non è più assegnato a nessuno: Omar non aveva accesso al cliente a cui è stato spostato',
    ])
  })

  it('says only that a ticket lost its assignee when it does not know why, as with a core newer than the page', () => {
    const newer = 'something newer' as unknown as 'ticket_moved'
    expect(said({ kind: 'assignee', old: omar, new: null, because: newer }, nora)).toEqual([
      'The ticket is no longer assigned to anyone: it had been assigned to Omar',
      'Il ticket non è più assegnato a nessuno: era assegnato a Omar',
    ])
  })

  it('leaves out who made it when that is not known here, as with a core newer than the page', () => {
    const unknown = { kind: 'something newer' } as unknown as MadeBy
    expect(said(reopened, unknown)).toEqual([
      'The state changed from Waiting to Open', 'Il ticket è passato dallo stato In attesa allo stato Aperto',
    ])
    expect(said({ kind: 'priority', old: 'low', new: 'urgent' }, unknown)).toEqual([
      'The priority changed from Low to Urgent', 'Il ticket è passato dalla priorità Bassa alla priorità Urgente',
    ])
    expect(said({ kind: 'customer', old: brightfield, new: oakmont }, unknown)).toEqual([
      'The ticket moved from Brightfield to Oakmont', 'Il ticket è stato spostato dal cliente Brightfield al cliente Oakmont',
    ])
    expect(said({ kind: 'customer', old: brightfield, new: null }, unknown)).toEqual([
      'The ticket moved from Brightfield to a customer outside your customer access',
      'Il ticket è stato spostato dal cliente Brightfield a un cliente fuori dal tuo accesso ai clienti',
    ])
    expect(said({ kind: 'customer', old: null, new: oakmont }, unknown)).toEqual([
      'The ticket moved to Oakmont from a customer outside your customer access',
      'Il ticket è stato spostato al cliente Oakmont da un cliente fuori dal tuo accesso ai clienti',
    ])
    expect(said({ kind: 'customer', old: null, new: null }, unknown)).toEqual([
      'The ticket moved between two customers outside your customer access',
      'Il ticket è stato spostato tra due clienti fuori dal tuo accesso ai clienti',
    ])
  })
})

describe('the writer of a received message', () => {
  const requester = { addresses: ['ines@example.com', 'ines.b@example.com'] }
  it('is the requester when it came from one of their addresses, however capitalized', () => {
    expect(writtenByRequester('Ines.B@Example.com', requester)).toBe(true)
  })
  it('is not the requester from another address, or on a ticket without one', () => {
    expect(writtenByRequester('tom@example.com', requester)).toBe(false)
    expect(writtenByRequester('ines@example.com', null)).toBe(false)
  })
})
