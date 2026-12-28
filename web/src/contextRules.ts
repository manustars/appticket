// What the open ticket's context offers beside its requester, its assets and the proposals, apart
// from how it is drawn (TicketLinks.tsx, TicketDetails.tsx): which of the cards with something to do
// it has, and what each lets the agent do. A card with nothing to show and nothing to do is not drawn.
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
  /** Saying that the ticket has no children and how it gets them, to whoever can attach them or write from it. */
  howToGetChildren: boolean
}

export function contextActions(ticket: TicketDetail, session: Rights): ContextActions {
  const closed = ticket.state === 'closed'
  const works = !closed && session.can('tickets.work')
  const { parent, children } = ticket
  // Resolving the children replies to each one's requester and changes its state. Both it and
  // announcing write to the key requesters of every customer the failure affects, which needs
  // access to all customers. Where the help desk sends no mail each child takes a note instead, which
  // is not replying.
  const replies = canInstallationWide(session, 'tickets.reply')
  const resolves = (replies || !ticket.can_send_mail) && canInstallationWide(session, 'tickets.work')
  // A help desk ticket that is not a child can become a parent, so an announcement can go out from
  // it before it has children, to the customers that use the services it links.
  const canBeParent = children.length > 0 || (ticket.customer.is_help_desk && !parent)
  const announce = replies && !closed && canBeParent
  return {
    linkServices: works,
    attach: works && !parent && children.length === 0,
    // A parent outside the access is not found for the core, which detaching writes on.
    detach: works && parent?.state != null,
    resolvable: resolves ? children.filter((c) => c.state === 'open' || c.state === 'waiting').length : 0,
    // Announcing changes no state, as often as needed while the parent is not closed.
    announce,
    howToGetChildren: canBeParent && children.length === 0 && (works || announce),
  }
}

/**
 * Which of the cards of the ticket's parent, children and announcements have something to show or to
 * do, whatever is left to say of the last change made from them (`cardStays`).
 */
export function contextCards(ticket: TicketDetail, session: Rights) {
  const { attach, howToGetChildren, announce } = contextActions(ticket, session)
  return {
    parent: Boolean(ticket.parent) || attach,
    children: ticket.children.length > 0 || howToGetChildren,
    announcements: announce,
  }
}

/** Likewise for the card of the services; `left` is how many there are to link. */
export const servicesCard = (ticket: TicketDetail, session: Rights, left: number) =>
  ticket.services.length > 0 || (contextActions(ticket, session).linkServices && left > 0)

/** The refusal of the last change made from a card, followed as the ticket is read again. */
export interface Refusal {
  /** null when nothing was refused. */
  error: unknown
  /** The ticket as it was last read. */
  ticket: TicketDetail
  /** Whether the card has offered its change since, so that the refusal no longer says why it does not. */
  past: boolean
}

export const noRefusal = (ticket: TicketDetail): Refusal => ({ error: null, ticket, past: false })

/**
 * The refusal once `ticket` was read, whose card now offers its change or not (`offered`). It is kept
 * from when it comes until the card offers the change again; a read that failed leaves the ticket as
 * it was, and decides nothing. `error` is another when the agent acted again.
 */
export function followRefusal(last: Refusal, error: unknown, ticket: TicketDetail, offered: boolean): Refusal {
  if (error !== last.error) return { error, ticket, past: false }
  if (ticket === last.ticket) return last
  return { error, ticket, past: last.past || offered }
}

/** What to say of it: beside the change while that is offered, and else as long as it says why it is not. */
export const refusalToShow = ({ error, past }: Refusal, offered: boolean) => (offered || !past ? error : null)

/** What a card has to say of the last change made from it. */
export interface LastChange {
  underWay: boolean
  /** Whether it says what was done. */
  result: boolean
  /** Why it was refused, while that is said (`refusalToShow`); null else. */
  refusal: unknown
}

/** Whether a card is drawn: while it has something of its own, or something to say of the last change. */
export const cardStays = (ofItsOwn: boolean, last: LastChange) =>
  ofItsOwn || last.underWay || last.result || last.refusal !== null

/** Of the services the ticket's customer uses, those that can still be linked to it. */
export const servicesLeft = (ticket: TicketDetail, used: Service[]) =>
  used.filter((s) => !s.retired_at && !ticket.services.some((l) => l.id === s.id))

/** Whether the agent may move the ticket to another customer, if there is one. */
export const mayMove = (ticket: TicketDetail, session: Pick<Session, 'can'>) =>
  ticket.state !== 'closed' && session.can('tickets.move')

/**
 * The customers the ticket can be moved to, the others among the agent's: none for an agent whose
 * customer access holds this customer alone, and moving is then not offered.
 */
export const customersToMoveTo = <C extends { id: string }>(
  ticket: TicketDetail, session: Pick<Session, 'can'>, customers: C[] | null,
): C[] => (mayMove(ticket, session) ? (customers ?? []).filter((c) => c.id !== ticket.customer.id) : [])
