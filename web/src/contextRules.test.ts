// Which cards the open ticket's context draws, and what each lets the agent do, by the ticket's
// state, its relations and the agent's role and customer access.
import { describe, expect, it } from 'vitest'
import type { Permission, Service, TicketDetail } from './api/client'
import {
  cardStays, contextActions, contextCards, customersToMoveTo, followRefusal, noRefusal, refusalToShow, servicesCard,
  servicesLeft,
} from './contextRules'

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
  state: 'open', customer, services: [], parent: null, is_parent: false, children: [], can_send_mail: true, ...fields,
}) as unknown as TicketDetail

/** The names of the cards drawn. */
function drawn(t: TicketDetail, who: typeof reader, left = 0) {
  const cards = { services: servicesCard(t, who, left), ...contextCards(t, who) }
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
    expect(drawn(ticket({ customer: helpDesk, is_parent: true }), everything)).toEqual(['parent', 'children', 'announcements'])
  })

  it('say how a ticket gets children to whoever can attach them, also without the right to announce', () => {
    const worker = agent(['tickets.work'])
    expect(drawn(ticket({ customer: helpDesk }), worker)).toEqual(['parent', 'children'])
    expect(contextActions(ticket({ customer: helpDesk }), worker).howToGetChildren).toBe(true)
    expect(contextActions(ticket({ customer: helpDesk, children: [child('open')] }), worker).howToGetChildren).toBe(false)
    expect(drawn(ticket({ customer: helpDesk, state: 'closed' }), worker)).toEqual([])
    expect(drawn(ticket(), worker)).toEqual(['parent'])
  })

  it("offer an announcement on the help desk's own ticket before it has children, unless it is a child", () => {
    expect(drawn(ticket({ customer: helpDesk }), everything)).toEqual(['parent', 'children', 'announcements'])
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

  it('resolves the children without the permission to reply where the help desk sends no mail', () => {
    const t = ticket({ customer: helpDesk, children: [child('open')], can_send_mail: false })
    expect(contextActions(t, agent(['tickets.work'])).resolvable).toBe(1)
    expect(contextActions(t, agent(['tickets.reply'])).resolvable).toBe(0)
    expect(contextActions(t, agent(['tickets.work'], false)).resolvable).toBe(0)
  })

  it('announces from a parent not closed, with the permission to reply and access to all customers', () => {
    const t = ticket({ customer: helpDesk, children: [child('resolved')] })
    expect(contextActions(t, agent(['tickets.reply'])).announce).toBe(true)
    expect(contextActions({ ...t, state: 'closed' }, agent(['tickets.reply'])).announce).toBe(false)
    expect(contextActions(t, agent(['tickets.work'])).announce).toBe(false)
    expect(contextActions(t, agent(['tickets.reply'], false)).announce).toBe(false)
  })
})

describe('a refusal', () => {
  const why = new Error('refused')
  /**
   * What is said of a refusal that came while the ticket was as first read: the ticket is then read
   * once per entry, which says whether the card offers its change; null is a read that failed.
   */
  function said(...reads: (boolean | null)[]) {
    let offered = true
    let t = ticket()
    let last = followRefusal(noRefusal(t), why, t, offered)
    for (const read of reads) {
      if (read !== null) {
        offered = read
        t = ticket()
      }
      last = followRefusal(last, why, t, offered)
    }
    return refusalToShow(last, offered)
  }

  it('stays when what refused the change is why it is no longer offered', () => {
    expect(said()).toBe(why)
    expect(said(false)).toBe(why)
    expect(said(false, false)).toBe(why)
  })

  it('stays beside the change while that is offered, and goes with it later', () => {
    expect(said(true, true)).toBe(why)
    expect(said(true, false)).toBeNull()
  })

  it('stays when the ticket cannot be read after it, whatever the next read says', () => {
    expect(said(null)).toBe(why)
    expect(said(null, false)).toBe(why)
  })

  it('is over once the change is offered again', () => {
    expect(said(false, true, false)).toBeNull()
  })

  it('is over once the agent acts again, and another starts anew', () => {
    const t = ticket()
    const over = { error: why, ticket: t, past: true }
    expect(refusalToShow(followRefusal(over, null, t, false), false)).toBeNull()
    const other = new Error('refused again')
    expect(refusalToShow(followRefusal(over, other, t, false), false)).toBe(other)
  })
})

describe('a card with nothing of its own left to show or to do', () => {
  const silent = { underWay: false, result: false, refusal: null }

  it('goes when it has nothing to say either, as after an announcement was cancelled', () => {
    // Refused, cancelled, then the ticket attached to a parent; or sent, the form opened again and
    // cancelled, then the ticket closed.
    expect(cardStays(false, silent)).toBe(false)
  })

  it('stays while a change is under way, and while it says what was done or why it was refused', () => {
    expect(cardStays(false, { ...silent, underWay: true })).toBe(true)
    expect(cardStays(false, { ...silent, result: true })).toBe(true)
    expect(cardStays(false, { ...silent, refusal: new Error('refused') })).toBe(true)
  })

  it('is drawn with nothing to say while it has something of its own', () => {
    expect(cardStays(true, silent)).toBe(true)
  })
})

describe('the customers to move the ticket to', () => {
  const both = [customer, helpDesk]
  it('are the others, while the ticket is not closed and the role allows moving it', () => {
    expect(customersToMoveTo(ticket(), everything, both)).toEqual([helpDesk])
    expect(customersToMoveTo(ticket({ state: 'resolved' }), everything, both)).toEqual([helpDesk])
    expect(customersToMoveTo(ticket({ state: 'closed' }), everything, both)).toEqual([])
    expect(customersToMoveTo(ticket(), agent(['tickets.work']), both)).toEqual([])
    expect(customersToMoveTo(ticket(), everything, [customer])).toEqual([])
    expect(customersToMoveTo(ticket(), everything, null)).toEqual([])
  })
})

it('the services left to link are those the customer uses that are neither linked nor retired', () => {
  const used = [
    { id: 'mail', retired_at: null }, { id: 'web', retired_at: null }, { id: 'fax', retired_at: '2026-01-07T09:00:00Z' },
  ] as Service[]
  const t = ticket({ services: [{ id: 'mail', name: 'E-mail' }] })
  expect(servicesLeft(t, used).map((s) => s.id)).toEqual(['web'])
})
