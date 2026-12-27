// What the open ticket's context offers beside its requester, its assets and the proposals, apart
// from how it is drawn (TicketLinks.tsx, TicketDetails.tsx): which cards it has, and what each lets the
// agent do. A card with nothing to show and nothing to do is not drawn.
import type { Service, TicketDetail } from './api/client'
import { canInstallationWide, type Session } from './session'

type Rights = Pick<Session, 'can' | 'allCustomers'>

export interface ContextActions {
  /** Linking and unlinking services: working the ticket, whose links do not change once it is closed. */
  linkServices: boolean
  /**
   * Attaching the ticket to a parent: any that has neither a parent nor children. A ticket that sent
   * an announcement and has no children is a parent for the core (`is_parent`) and can still be
   * attached, so that is not asked; children outside the agent's customer access make the core refuse.
   */
  attach: boolean
  detach: boolean
  /** How many children the agent can resolve from here. */
  resolvable: number
  announce: boolean
}

export function contextActions(ticket: TicketDetail, session: Rights): ContextActions {
  const closed = ticket.state === 'closed'
  const works = !closed && session.can('tickets.work')
  const { parent, children } = ticket
  // Resolving the children replies to each one's requester and changes its state. Both it and
  // announcing write to the key requesters of every customer the failure affects, which needs
  // access to all customers.
  const replies = canInstallationWide(session, 'tickets.reply')
  const resolves = replies && canInstallationWide(session, 'tickets.work')
  // A help desk ticket that is not a child can become a parent, so an announcement can go out from
  // it before it has children, to the customers that use the services it links.
  const canBeParent = children.length > 0 || (ticket.customer.is_help_desk && !parent)
  return {
    linkServices: works,
    attach: works && !parent && children.length === 0,
    // A parent outside the access is not found for the core, which detaching writes on.
    detach: works && parent?.state != null,
    resolvable: resolves ? children.filter((c) => c.state === 'open' || c.state === 'waiting').length : 0,
    // Announcing changes no state, as often as needed while the parent is not closed.
    announce: replies && !closed && canBeParent,
  }
}

/** Which of the cards that also let the agent do something are drawn; `left` is how many services there are to link. */
export function contextCards(ticket: TicketDetail, session: Rights, left = 0) {
  const { linkServices, attach, announce } = contextActions(ticket, session)
  return {
    services: ticket.services.length > 0 || (linkServices && left > 0),
    parent: Boolean(ticket.parent) || attach,
    children: ticket.children.length > 0,
    announcements: announce,
  }
}

/** Of the services the ticket's customer uses, those that can still be linked to it. */
export const servicesLeft = (ticket: TicketDetail, used: Service[]) =>
  used.filter((s) => !s.retired_at && !ticket.services.some((l) => l.id === s.id))

/** Whether the agent may move the ticket to another customer, if there is one. */
export const mayMove = (ticket: TicketDetail, session: Pick<Session, 'can'>) =>
  ticket.state !== 'closed' && session.can('tickets.move')

/**
 * Whether moving is offered: only when there is another customer to move the ticket to. An agent
 * whose customer access holds this customer alone has none.
 */
export const canMove = (ticket: TicketDetail, session: Pick<Session, 'can'>, customers: { id: string }[] | null) =>
  mayMove(ticket, session) && Boolean(customers?.some((c) => c.id !== ticket.customer.id))
