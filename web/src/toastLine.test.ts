// Which toast is shown and which wait.
import { describe, expect, it } from 'vitest'
import { come, gone, letGo, type Line } from './toastLine'

interface One { words: string; action?: string; rank?: 'refusal' | 'yields' }
const undoA: One = { words: 'A', action: 'Undo' }
const undoB: One = { words: 'B', action: 'Undo' }
const undoC: One = { words: 'C', action: 'Undo' }
const closed: One = { words: 'Closed' }
const undone: One = { words: 'Undone', rank: 'yields' }
const refused: One = { words: 'Refused', rank: 'refusal' }
const refusedToo: One = { words: 'Refused too', rank: 'refusal' }
const nothing: Line<One> = { shown: null, waiting: [] }
const line = (shown: One, ...waiting: One[]): Line<One> => ({ shown, waiting })

describe('a toast that comes', () => {
  it('takes the place of the one shown', () => {
    expect(come(nothing, undoA, false)).toEqual(line(undoA))
    expect(come(line(undoA), undoB, false)).toEqual(line(undoB))
    expect(come(line(undoA), closed, false)).toEqual(line(closed))
    expect(come(line(undone), undoA, false)).toEqual(line(undoA))
  })

  it('waits while the button of the one shown is in use, the latest alone', () => {
    expect(come(line(undoA), undoB, true)).toEqual(line(undoA, undoB))
    expect(come(line(undoA, undoB), undoC, true)).toEqual(line(undoA, undoC))
    expect(letGo(line(undoA, undoB))).toEqual(line(undoB))
  })
})

describe('the word that an undoing is done', () => {
  it('waits for the time of a toast with a button, the latest alone', () => {
    expect(come(nothing, undone, false)).toEqual(line(undone))
    expect(come(line(closed), undone, false)).toEqual(line(undone))
    expect(come(line(undoB), undone, false)).toEqual(line(undoB, undone))
    expect(come(line(undoB, undone), { ...undone, words: 'last' }, false)).toEqual(line(undoB, { ...undone, words: 'last' }))
    expect(come(line(undoB, undone), undoC, false)).toEqual(line(undoC, undone))
    const kept = line(undoA, undone)
    expect(letGo(kept)).toBe(kept)
  })
})

describe('a refusal', () => {
  it('is shown at once, and a toast whose button was not pressed comes back after it', () => {
    expect(come(line(undone), refused, false)).toEqual(line(refused))
    const shown = come(line(undoB, undone), refused, false)
    expect(shown).toEqual(line(refused, undoB, undone))
    expect(gone(shown)).toEqual(line(undoB, undone))
  })

  it('keeps its whole time: the word of another undoing that ends 31 ms later waits', () => {
    expect(come(line(refused), undone, false)).toEqual(line(refused, undone))
  })

  it('keeps it also when a change under way lands just after, or the pointer leaves it', () => {
    const shown = come(line(refused), undoC, false)
    expect(shown).toEqual(line(refused, undoC))
    expect(come(shown, undoB, false)).toEqual(line(refused, undoB))
    expect(letGo(shown)).toBe(shown)
  })

  it('waits for one toast at most, the one whose button is in use, and goes before the others', () => {
    const waiting = come(line(undoA, undoB, undone), refused, true)
    expect(waiting).toEqual(line(undoA, refused, undoB, undone))
    expect(letGo(waiting)).toEqual(line(refused, undoB, undone))
    expect(letGo(line(undoA, refused))).toEqual(line(refused, undoA))
  })

  it('leaves the one before it its time', () => {
    expect(come(line(refused, undoB), refusedToo, false)).toEqual(line(refused, refusedToo, undoB))
  })
})

it('the last toast goes, and none is shown', () => {
  expect(gone(line(undone))).toEqual(nothing)
})
