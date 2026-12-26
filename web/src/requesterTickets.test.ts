// Which of a requester's other tickets their card on an open ticket shows.
import { afterEach, describe, expect, it, vi } from 'vitest'
import { otherTickets, ticketsOfRequester } from './requesterTickets'

const ticket = (number: number) => ({ number })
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

describe("reading the requester's tickets", () => {
  afterEach(() => vi.unstubAllGlobals())

  it('reads every page of those not closed, open ones first as on the bench, a ticket on two pages once', async () => {
    const row = (id: string, number: number) => ({ id, number })
    const pages = [
      new Response(JSON.stringify([row('a', 1), row('b', 2)]), { headers: { 'hd-next-cursor': 'after-b' } }),
      new Response(JSON.stringify([row('b', 2), row('c', 3)])),
    ]
    const asked: string[] = []
    vi.stubGlobal('fetch', (path: string) => {
      asked.push(path)
      return Promise.resolve(pages[asked.length - 1])
    })
    expect(numbers(await ticketsOfRequester('luca', false))).toEqual([1, 2, 3])
    expect(asked.map((path) => Object.fromEntries(new URLSearchParams(path.split('?')[1])))).toEqual([
      { requester: 'luca', state: 'open,waiting,resolved', order: 'bench', limit: '200' },
      { requester: 'luca', state: 'open,waiting,resolved', order: 'bench', limit: '200', cursor: 'after-b' },
    ])
  })
})
