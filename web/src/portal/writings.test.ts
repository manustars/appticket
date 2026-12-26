// What the requester writes on their tickets, kept while they go from one to another.
import { describe, expect, it } from 'vitest'
import { createWritings } from './writings'

/** A sending that the test ends when it wants to. */
function sending() {
  let deliver!: (number: number) => void
  let fail!: (error: unknown) => void
  const answer = new Promise<number>((resolve, reject) => { deliver = resolve; fail = reject })
  return { answer: () => answer, deliver, fail }
}

describe('what is written on a ticket', () => {
  it('is kept for its ticket alone', () => {
    const writings = createWritings()
    writings.write(5, 'half written')
    expect(writings.on(5).body).toBe('half written')
    expect(writings.on(6).body).toBe('')
  })

  it('cannot change while it is being sent, and goes once it is', async () => {
    const writings = createWritings()
    writings.write(5, 'the printer is on fire')
    const { answer, deliver } = sending()
    const sent = writings.send(5, answer)
    expect(writings.on(5)).toMatchObject({ body: 'the printer is on fire', sending: true })
    writings.write(5, 'something else')
    expect(writings.on(5).body).toBe('the printer is on fire')
    deliver(5)
    await expect(sent).resolves.toBe(5)
    expect(writings.on(5)).toMatchObject({ body: '', sending: false, error: null })
  })

  it('stays with the reason when it could not be sent, until it is sent again', async () => {
    const writings = createWritings()
    writings.write(5, 'the printer is on fire')
    const first = sending()
    const refused = writings.send(5, first.answer)
    writings.write(6, 'written meanwhile')
    first.fail('unreachable')
    await expect(refused).rejects.toBe('unreachable')
    expect(writings.on(5)).toEqual({ body: 'the printer is on fire', sending: false, error: 'unreachable' })
    expect(writings.on(6).body).toBe('written meanwhile')
    writings.write(5, 'the printer is on fire again')
    expect(writings.on(5).error).toBe('unreachable')
    void writings.send(5, sending().answer)
    expect(writings.on(5).error).toBeNull()
  })

  it('is told to who shows it, and the same is given while nothing changes', () => {
    const writings = createWritings()
    let told = 0
    const stop = writings.subscribe(() => { told += 1 })
    writings.write(5, 'a')
    expect(told).toBe(1)
    expect(writings.on(5)).toBe(writings.on(5))
    expect(writings.on(6)).toBe(writings.on(7))
    stop()
    writings.write(5, 'ab')
    expect(told).toBe(1)
  })
})
