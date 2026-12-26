// The numbers behind a chart: the values its axis is marked at, where a column stands and how far it
// goes, and which of the labels under the axis fit. The core counts, and the pieces that draw
// (ColumnChart.tsx, ChartCard.tsx) ask here where. Lengths are in pixels.

/** What a chart shows under one name: a day, a week, a month. */
export interface Slot {
  /** Its name in short, under the axis. */
  label: string
  /** Its name in full, in the tooltip and in the table. */
  name: string
  /** What to know to read its values, as that it is only a part of a week. */
  note?: string
}

/** The values of one thing over the slots of a chart, one for each. */
export interface Series {
  name: string
  /**
   * Its colour among the two of the charts (--series-1 and --series-2): the same thing has the same
   * one in every chart. The second has a hatching too, so that the colour never tells them apart alone.
   */
  colour: 1 | 2
  values: number[]
}

/** The most lines an axis is marked with above its zero. */
const MOST_STEPS = 5

/**
 * The values to mark the axis of a count at: from zero to the first at `max` or above it, at equal
 * steps of 1, 2 or 5 times a power of ten, so that they are always whole. Never one alone: where
 * nothing is counted they are 0 and 1.
 */
export function countTicks(max: number): number[] {
  const top = Math.max(1, max)
  let step = 1
  for (let power = 1; step * MOST_STEPS < top; power *= 10) {
    step = [power, 2 * power, 5 * power].find((s) => s * MOST_STEPS >= top) ?? 10 * power
  }
  return Array.from({ length: Math.ceil(top / step) + 1 }, (_, i) => i * step)
}

/** How high a value stands on an axis `height` high that ends at `top`: 0 at its foot. */
export const heightOf = (value: number, top: number, height: number) => (value / top) * height

/** The least a column that counts something shows, or a few tickets beside many would look like none. */
const LEAST_COLUMN = 2
const BETWEEN_COLUMNS = 2
const WIDEST_COLUMN = 16

/** The height of a column: what its value stands for, and seen unless that is zero. */
export const columnHeight = (value: number, top: number, height: number) =>
  value === 0 ? 0 : Math.max(LEAST_COLUMN, heightOf(value, top, height))

/**
 * Where the columns of a slot `band` wide stand, one for each of `series`, side by side in the
 * middle of it: from where each starts, and how wide they are.
 */
export function columnsIn(band: number, series: number): { starts: number[]; width: number } {
  const between = BETWEEN_COLUMNS * (series - 1)
  const width = Math.max(1, Math.min(WIDEST_COLUMN, (band * 0.72 - between) / series))
  const first = (band - (width * series + between)) / 2
  return { starts: Array.from({ length: series }, (_, i) => first + i * (width + BETWEEN_COLUMNS)), width }
}

/**
 * Whether the slot at `index` of `count` has its label under an axis `width` wide on which a label
 * takes `room`: as many as fit at equal steps, and the last one always.
 */
export function isLabelled(index: number, count: number, width: number, room: number): boolean {
  const every = Math.ceil(count / Math.max(1, Math.floor(width / room)))
  return (count - 1 - index) % every === 0
}

/** The outline of a column that stands on `foot`, its top corners rounded. */
export function columnPath(x: number, foot: number, width: number, height: number): string {
  const top = foot - height
  const round = Math.min(4, width / 2, height)
  const right = x + width
  return `M${x},${foot}V${top + round}Q${x},${top} ${x + round},${top}`
    + `H${right - round}Q${right},${top} ${right},${top + round}V${foot}Z`
}

const BESIDE_COLUMNS = 10

/**
 * Where the tooltip of a slot stands in a chart `width` wide: beside its columns, which go from
 * `start` to `end`, on the side with more room and no wider than that, so that it is never outside
 * the chart nor over what it tells of. Given as the distance from the chart's left or right.
 */
export function tooltipPlace(start: number, end: number, width: number):
{ left: number; maxWidth: number } | { right: number; maxWidth: number } {
  const [before, after] = [start - BESIDE_COLUMNS, width - end - BESIDE_COLUMNS]
  return after >= before
    ? { left: end + BESIDE_COLUMNS, maxWidth: after }
    : { right: width - start + BESIDE_COLUMNS, maxWidth: before }
}
