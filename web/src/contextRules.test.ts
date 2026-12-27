// Which cards the open ticket's context draws, and what each lets the agent do, by the ticket's
// state, its relations and the agent's role and customer access.
import { describe, expect, it } from 'vitest'
import type { Permission, Service, TicketDetail } from './api/client'
import { canMove, contextActions, contextCards, servicesLeft } from './contextRules'

const agent = (permissions: Permission[], allCustomers = true) => ({
  can: (permission: Permission) => permissions.includes(permission),
  allCustomers,
})
const everything = agent(['tickets.work', 'tickets.reply', 'tickets.move'])
const reader = agent([])

const customer = { id: 'brightfield', name: 'Brightfield', is_help_desk: false }
const helpDesk = { id: 'help-desk', name: 'Help desk', is_help_desk: true }
const parent = { number: 3, title: 'Mail is down', state: 'open', customer_name: 'Help desk' }
const child = (state: string) => ({ number: 4, title: 'No mail', state, customer_name: 'Brightfield' })
const ticket = (fields: object = {}) => ({
  state: 'open', customer, services: [], parent: null, is_parent: false, children: [], ...fields,
}) as unknown as TicketDetail

/** The names of the cards drawn. */
function drawn(t: TicketDetail, who: typeof reader, left = 0) {
  const cards = contextCards(t, who, left)
  return Object.entries(cards).filter(([, shown]) => shown).map(([name]) => name)
}

describe('the cards of the context', () => {
  it('leave out what has nothing to show and nothing to do', () => {
    expect(drawn(ticket(), reader)).toEqual([])
    expect(drawn(ticket({ state: 'closed' }), everything, 2)).toEqual([])
  })

  it('offer to attach a ticket to a parent, and to link a service while the customer uses another', () => {
    expect(drawn(ticket(), everything)).toEqual(['parent'])
    expect(drawn(ticket(), everything, 1)).toEqual(['services', 'parent'])
  })

  it('show to whoever can only read, and on a closed ticket, what the ticket has', () => {
    const linked = { services: [{ id: 's', name: 'E-mail' }], parent }
    expect(drawn(ticket(linked), reader)).toEqual(['services', 'parent'])
    expect(drawn(ticket({ ...linked, state: 'closed' }), everything)).toEqual(['services', 'parent'])
  })

  it('show the children in place of the parent, which a parent cannot have', () => {
    const t = ticket({ customer: helpDesk, is_parent: true, children: [child('open')] })
    expect(drawn(t, everything)).toEqual(['children', 'announcements'])
    expect(drawn(t, reader)).toEqual(['children'])
  })

  it('still offer a parent for a ticket that sent an announcement and has no children', () => {
    expect(drawn(ticket({ customer: helpDesk, is_parent: true }), everything)).toEqual(['parent', 'announcements'])
  })

  it("offer an announcement on the help desk's own ticket before it has children, unless it is a child", () => {
    expect(drawn(ticket({ customer: helpDesk }), everything)).toEqual(['parent', 'announcements'])
    expect(drawn(ticket({ customer: helpDesk }), reader)).toEqual([])
    expect(drawn(ticket({ customer: helpDesk, parent }), everything)).toEqual(['parent'])
  })
})

describe('what the context lets the agent do', () => {
  it('detaches from a parent the agent can see, and not from one outside their customer access', () => {
    expect(contextActions(ticket({ parent }), everything)).toMatchObject({ detach: true, attach: false })
    expect(contextActions(ticket({ parent: { number: 3, title: 'Mail is down' } }), everything).detach).toBe(false)
    expect(contextActions(ticket({ parent }), reader).detach).toBe(false)
    expect(contextActions(ticket({ parent, state: 'closed' }), everything).detach).toBe(false)
  })

  it('counts the children to resolve, the open and the waiting ones, also from a closed parent', () => {
    const children = ['open', 'waiting', 'resolved', 'closed'].map(child)
    expect(contextActions(ticket({ customer: helpDesk, children }), everything).resolvable).toBe(2)
    expect(contextActions(ticket({ customer: helpDesk, children, state: 'closed' }), everything).resolvable).toBe(2)
  })

  it('resolves the children only with both permissions and access to all customers', () => {
    const t = ticket({ customer: helpDesk, children: [child('open')] })
    expect(contextActions(t, agent(['tickets.work'])).resolvable).toBe(0)
    expect(contextActions(t, agent(['tickets.reply'])).resolvable).toBe(0)
    expect(contextActions(t, agent(['tickets.work', 'tickets.reply'], false)).resolvable).toBe(0)
  })

  it('announces from a parent not closed, with the permission to reply and access to all customers', () => {
    const t = ticket({ customer: helpDesk, children: [child('resolved')] })
    expect(contextActions(t, agent(['tickets.reply'])).announce).toBe(true)
    expect(contextActions({ ...t, state: 'closed' }, agent(['tickets.reply'])).announce).toBe(false)
    expect(contextActions(t, agent(['tickets.work'])).announce).toBe(false)
    expect(contextActions(t, agent(['tickets.reply'], false)).announce).toBe(false)
  })
})

describe('moving to another customer', () => {
  const both = [customer, helpDesk]
  it('is offered while the ticket is not closed and there is another customer to move it to', () => {
    expect(canMove(ticket(), everything, both)).toBe(true)
    expect(canMove(ticket({ state: 'resolved' }), everything, both)).toBe(true)
    expect(canMove(ticket({ state: 'closed' }), everything, both)).toBe(false)
    expect(canMove(ticket(), agent(['tickets.work']), both)).toBe(false)
    expect(canMove(ticket(), everything, [customer])).toBe(false)
    expect(canMove(ticket(), everything, null)).toBe(false)
  })
})

it('the services left to link are those the customer uses that are neither linked nor retired', () => {
  const used = [
    { id: 'mail', retired_at: null }, { id: 'web', retired_at: null }, { id: 'fax', retired_at: '2026-01-07T09:00:00Z' },
  ] as Service[]
  const t = ticket({ services: [{ id: 'mail', name: 'E-mail' }] })
  expect(servicesLeft(t, used).map((s) => s.id)).toEqual(['web'])
})
