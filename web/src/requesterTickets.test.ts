// Which of a requester's other tickets their card on an open ticket shows.
import { describe, expect, it } from 'vitest'
import type { TicketState } from './api/client'
import { otherTickets } from './requesterTickets'

const ticket = (number: number, state: TicketState = 'open') => ({ number, state })
const numbers = (tickets: { number: number }[]) => tickets.map((t) => t.number)

describe("the requester's other tickets", () => {
  it('leave out the open ticket itself', () => {
    const { shown, more } = otherTickets([ticket(7), ticket(8), ticket(9)], 8, false)
    expect(numbers(shown)).toEqual([7, 9])
    expect(more).toBe(0)
  })

  it('are none when the requester has this one alone', () => {
    expect(otherTickets([ticket(8)], 8, false)).toEqual({ shown: [], more: 0 })
  })

  it('come open first, then waiting, then resolved, each in the order they were read', () => {
    const read = [ticket(1, 'resolved'), ticket(2, 'waiting'), ticket(3), ticket(4, 'waiting'), ticket(5)]
    expect(numbers(otherTickets(read, 8, false).shown)).toEqual([3, 5, 2, 4, 1])
  })

  it('stop at five, and say how many more there are', () => {
    const { shown, more } = otherTickets([1, 2, 3, 4, 5, 6, 7].map((n) => ticket(n)), 8, false)
    expect(numbers(shown)).toEqual([1, 2, 3, 4, 5])
    expect(more).toBe(2)
  })

  it('show them all when asked', () => {
    const { shown, more } = otherTickets([1, 2, 3, 4, 5, 6, 7].map((n) => ticket(n)), 8, true)
    expect(shown).toHaveLength(7)
    expect(more).toBe(2)
  })
})
