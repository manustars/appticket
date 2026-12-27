// The numbers behind a chart: the marks of its axis, its columns and the names under it.
import { describe, expect, it } from 'vitest'
import {
  barPath, barsIn, barsUnder, columnHeight, columnPath, columnsIn, countTicks, cutName, heightOf, isLabelled, linePath, shareTicks, tooltipPlace, valueWords, hoursEvery, shadeOf, slotOnKey,
} from './chart'

describe('the marks of the axis of a count', () => {
  it.each([
    [0, [0, 1]],
    [1, [0, 1]],
    [2, [0, 1, 2]],
    [5, [0, 1, 2, 3, 4, 5]],
    [6, [0, 2, 4, 6]],
    [8, [0, 2, 4, 6, 8]],
    [11, [0, 5, 10, 15]],
    [26, [0, 10, 20, 30]],
    [50, [0, 10, 20, 30, 40, 50]],
    [51, [0, 20, 40, 60]],
    [101, [0, 50, 100, 150]],
    [12_345, [0, 5000, 10_000, 15_000]],
    [300_000, [0, 100_000, 200_000, 300_000]],
  ])('up to %i', (max, ticks) => {
    expect(countTicks(max)).toEqual(ticks)
  })
})

describe('a column', () => {
  it('is as high as its share of the axis', () => {
    expect(heightOf(0, 8, 200)).toBe(0)
    expect(heightOf(6, 8, 200)).toBe(150)
    expect(columnHeight(8, 8, 200)).toBe(200)
  })

  it('shows one ticket beside many, and nothing for none', () => {
    expect(columnHeight(1, 100_000, 200)).toBe(2)
    expect(columnHeight(0, 100_000, 200)).toBe(0)
  })

  it('is round at its top, by no more than it is high', () => {
    expect(columnPath(10, 200, 16, 50)).toBe('M10,200V154Q10,150 14,150H22Q26,150 26,154V200Z')
    expect(columnPath(10, 200, 16, 2)).toBe('M10,200V200Q10,198 12,198H24Q26,198 26,200V200Z')
  })
})

describe('the columns of a slot', () => {
  it('stand side by side in the middle, no wider than they need', () => {
    // 100 wide: 33 empty, 16 of a column, 2 between, 16 of the other, 33 empty.
    expect(columnsIn(100, 2)).toEqual({ starts: [33, 51], width: 16 })
    expect(columnsIn(100, 1)).toEqual({ starts: [42], width: 16 })
  })

  it.each([8, 10, 25, 40])('stay apart and inside a slot %i wide', (band) => {
    const { starts: [first, second], width } = columnsIn(band, 2)
    expect(width).toBeGreaterThanOrEqual(1)
    expect(first).toBeGreaterThan(0)
    expect(second - (first + width)).toBeCloseTo(2)
    expect(second + width).toBeLessThan(band)
  })
})

describe('the tooltip of a slot', () => {
  // Charts 400 wide, their axis 40 from the left; the columns, 34 wide, in the middle of each slot.
  it.each([
    ['the only one: on its left', 203, 237, { right: 207, maxWidth: 193 }],
    ['the first of two', 113, 147, { left: 157, maxWidth: 243 }],
    ['the second of two', 293, 327, { right: 117, maxWidth: 283 }],
    ['the one in the middle of three', 203, 237, { right: 207, maxWidth: 193 }],
    ['the last of many', 392, 398, { right: 18, maxWidth: 382 }],
  ])('%s', (_, start, end, place) => {
    expect(tooltipPlace(start, end, 400)).toEqual(place)
  })

  it.each([260, 360, 1200])('is inside a chart %i wide, whichever slot it is of', (width) => {
    for (let count = 1; count <= 40; count++) {
      const band = (width - 40) / count
      const { starts, width: column } = columnsIn(band, 2)
      for (let i = 0; i < count; i++) {
        const place = tooltipPlace(40 + band * i + starts[0], 40 + band * i + starts[1] + column, width)
        const edge = 'left' in place ? place.left : place.right
        expect(edge).toBeGreaterThan(0)
        expect(edge + place.maxWidth).toBeLessThanOrEqual(width)
        expect(place.maxWidth).toBeGreaterThan(100)
      }
    }
  })
})

describe('horizontal bars', () => {
  it('start after the longest name and leave room for the longest value', () => {
    // Desktop and Terminal: 8 letters of 8 and 14; 120: 3 digits of 8 and 14.
    expect(barsIn(500, ['Desktop', 'Terminal'], ['120', '3'])).toEqual({ left: 78, room: 384, letters: 8 })
  })

  it('keep half of a narrow chart whatever the names, and are never less than nothing', () => {
    expect(barsIn(200, ['A topic with a very long name'], ['12'])).toEqual({ left: 100, room: 70, letters: 10 })
    expect(barsIn(20, ['Desktop'], ['12'])).toEqual({ left: 10, room: 0, letters: 0 })
  })

  it('are as wide as the chart under names too long to be beside them', () => {
    expect(barsUnder(326, 6, ['78% (4,316 h)'])).toEqual({ left: 6, room: 202, letters: 44 })
    expect(barsUnder(10, 6, ['12'])).toEqual({ left: 6, room: 0, letters: 0 })
  })

  it('have their names whole where there is room, else cut with an ellipsis', () => {
    expect(cutName('Terminal', 8)).toBe('Terminal')
    expect(cutName('A topic with a very long name', 10)).toBe('A topic w…')
    expect(cutName('A topic with a very long name', 9)).toBe('A topic…')
    expect(cutName('Desktop', 0)).toBe('…')
  })

  it('are round at their far end, by no more than they are long', () => {
    expect(barPath(78, 9, 50, 14)).toBe('M78,9H124Q128,9 128,13V19Q128,23 124,23H78Z')
    expect(barPath(78, 9, 2, 14)).toBe('M78,9H78Q80,9 80,11V21Q80,23 78,23H78Z')
  })
})

describe('the labels under the axis', () => {
  const named = (count: number, width: number) =>
    Array.from({ length: count }, (_, i) => i).filter((i) => isLabelled(i, count, width, 70))

  it.each([
    ['all of them where they fit', 7, 1000, [0, 1, 2, 3, 4, 5, 6]],
    ['one alone', 1, 300, [0]],
    ['every other one', 6, 300, [1, 3, 5]],
    ['a few in a narrow window', 31, 300, [6, 14, 22, 30]],
    ['the last where one fits', 31, 60, [30]],
  ])('%s', (_, count, width, expected) => {
    expect(named(count, width)).toEqual(expected)
  })
})

describe('the marks of the axis of shares', () => {
  it.each([
    [100, [60, 80, 100]],
    [66, [60, 80, 100]],
    [60, [60, 80, 100]],
    [59, [40, 60, 80, 100]],
    [20, [20, 40, 60, 80, 100]],
    [0, [0, 20, 40, 60, 80, 100]],
  ])('down to %i', (least, ticks) => {
    expect(shareTicks(least)).toEqual(ticks)
  })
})

describe('a line', () => {
  const path = (values: (number | null)[]) => linePath(values, (i) => i * 10, (value) => 100 - value)

  it('goes through the points of its values', () => {
    expect(path([90, 100, 0])).toBe('M0,10L10,0L20,100')
  })
  it('stops where there is no value and starts again after it', () => {
    expect(path([null, 90, null, null, 80, 70])).toBe('M10,10M40,20L50,30')
    expect(path([null, null])).toBe('')
  })
})

describe('a value in words', () => {
  const plain = (value: number) => String(value)

  it('is its number, or a dash where there is none', () => {
    const series = { name: 'Opened', colour: 1 as const, values: [0, null] }
    expect([0, 1].map((i) => valueWords(series, i, plain))).toEqual(['0', '–'])
  })
  it('is what the series says it is', () => {
    const series = { name: 'Solution', colour: 2 as const, values: [90, null], words: ['90% (9 of 10)', 'None ended'] }
    expect([0, 1].map((i) => valueWords(series, i, plain))).toEqual(['90% (9 of 10)', 'None ended'])
  })
})

describe('the grid of a week', () => {
  it('shades a cell by its share of the fullest, and one that counts anything', () => {
    expect([0, 1, 25, 26, 50, 75, 76, 100].map((value) => shadeOf(value, 100))).toEqual([0, 1, 1, 2, 2, 3, 4, 4])
    expect(shadeOf(1, 1000)).toBe(1)
    expect(shadeOf(1, 1)).toBe(4)
    expect(shadeOf(0, 0)).toBe(0)
  })
  it.each([[45, 1], [22, 1], [12, 2], [10, 3], [5, 6], [2, 12]])('with cells %d wide writes the hours every %d', (cell, every) => {
    expect(hoursEvery(cell)).toBe(every)
  })
})

describe('the keys of a chart', () => {
  it('go along its slots, and stop at its ends', () => {
    const go = (key: string, from: number) => slotOnKey(key, from, 5, { back: 'ArrowLeft', on: 'ArrowRight' })
    expect([go('ArrowRight', 1), go('ArrowRight', 4), go('ArrowLeft', 1), go('ArrowLeft', 0)]).toEqual([2, 4, 0, 0])
    expect([go('Home', 3), go('End', 3), go('ArrowUp', 3), go('Tab', 3)]).toEqual([0, 4, undefined, undefined])
  })
  it('go along a row of a grid and from row to row, never out of it', () => {
    // Three rows of four.
    const go = (key: string, from: number) => slotOnKey(key, from, 12, { back: 'ArrowLeft', on: 'ArrowRight', across: 4 })
    expect([go('ArrowRight', 5), go('ArrowRight', 7), go('ArrowLeft', 4)]).toEqual([6, 7, 4])
    expect([go('ArrowDown', 5), go('ArrowDown', 9), go('ArrowUp', 5), go('ArrowUp', 2)]).toEqual([9, 9, 1, 2])
    expect([go('Home', 6), go('End', 6)]).toEqual([0, 11])
  })
})
