// The portal's addresses after `#`, besides a sign-in link's: the requester's tickets, one of them,
// and the form of a new one.

export const portalHomeHref = '#/'
export const portalTicketHref = (number: number) => `#/tickets/${number}`
export const portalNewTicketHref = '#/tickets/new'

/** The number of the ticket a portal address opens, as written there, or null for the list. */
export function ticketInAddress(hash: string): string | null {
  return /^#\/tickets\/(\d+)$/.exec(hash)?.[1] ?? null
}

/** Whether a portal address opens the form of a new ticket. */
export function newTicketInAddress(hash: string): boolean {
  return hash === portalNewTicketHref
}

/** A ticket's number as an address writes it; null when too long to be any ticket's. */
export function ticketNumber(numberInAddress: string): number | null {
  const number = Number(numberInAddress)
  return Number.isSafeInteger(number) ? number : null
}
