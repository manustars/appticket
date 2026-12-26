// The numbers behind a chart: the marks of its axis, its columns and the names under it.
import { describe, expect, it } from 'vitest'
import { columnHeight, columnPath, columnsIn, countTicks, heightOf, isNamed } from './chart'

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

describe('the names under the axis', () => {
  const named = (count: number, width: number) =>
    Array.from({ length: count }, (_, i) => i).filter((i) => isNamed(i, count, width, 70))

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
