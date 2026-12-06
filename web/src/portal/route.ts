// The portal's addresses after `#`, besides a sign-in link's: the requester's tickets, and one of
// them.

export const portalHomeHref = '#/'
export const portalTicketHref = (number: number) => `#/tickets/${number}`

/** The ticket a portal address opens, or null for the list. */
export function ticketInAddress(hash: string): number | null {
  const match = /^#\/tickets\/(\d+)$/.exec(hash)
  return match ? Number(match[1]) : null
}
