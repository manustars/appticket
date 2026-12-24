// How long a toast stays: six seconds, not counting the time it is held.
import { describe, expect, it } from 'vitest'
import { held, leftAt, released, shownAt, toastLife } from './toastClock'

describe('how long a toast stays', () => {
  it('lasts six seconds', () => {
    expect(toastLife).toBe(6000)
  })

  it('goes six seconds after it is shown', () => {
    const clock = shownAt(1000)
    expect(leftAt(clock, 1000)).toBe(6000)
    expect(leftAt(clock, 4500)).toBe(2500)
    expect(leftAt(clock, 7000)).toBe(0)
  })

  it('has nothing left after its time, never less', () => {
    expect(leftAt(shownAt(1000), 60000)).toBe(0)
  })

  it('does not go while it is held, however long', () => {
    const clock = held(shownAt(0), 2000)
    expect(leftAt(clock, 2000)).toBe(4000)
    expect(leftAt(clock, 90000)).toBe(4000)
  })

  it('goes on from where it was when it is released', () => {
    const clock = released(held(shownAt(0), 2000), 10000)
    expect(leftAt(clock, 10000)).toBe(4000)
    expect(leftAt(clock, 13000)).toBe(1000)
    expect(leftAt(clock, 14000)).toBe(0)
  })

  it('adds up the time it ran between one hold and the next', () => {
    let clock = released(held(shownAt(0), 1000), 5000)
    clock = released(held(clock, 7000), 20000)
    expect(leftAt(clock, 20000)).toBe(3000)
  })

  it('is held once, however many times it is told', () => {
    const clock = held(held(shownAt(0), 2000), 5000)
    expect(leftAt(clock, 9000)).toBe(4000)
  })

  it('gains nothing from being released while it runs', () => {
    const clock = released(shownAt(0), 3000)
    expect(leftAt(clock, 3000)).toBe(3000)
  })

  it('shown while it is held, as in place of one the pointer is on, does not start to go', () => {
    const clock = shownAt(1000, true)
    expect(leftAt(clock, 1000)).toBe(6000)
    expect(leftAt(clock, 90000)).toBe(6000)
    expect(leftAt(released(clock, 90000), 93000)).toBe(3000)
  })

  it('held after its time, has nothing left', () => {
    expect(leftAt(held(shownAt(0), 7000), 7000)).toBe(0)
  })
})
