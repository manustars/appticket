// The portal's addresses after `#`, besides a sign-in link's: the requester's tickets, and one of
// them.

export const portalHomeHref = '#/'
export const portalTicketHref = (number: number) => `#/tickets/${number}`

/** The number of the ticket a portal address opens, as written there, or null for the list. */
export function ticketInAddress(hash: string): string | null {
  return /^#\/tickets\/(\d+)$/.exec(hash)?.[1] ?? null
}

/** A ticket's number as an address writes it; null when too long to be any ticket's. */
export function ticketNumber(numberInAddress: string): number | null {
  const number = Number(numberInAddress)
  return Number.isSafeInteger(number) ? number : null
}
