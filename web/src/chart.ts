// The numbers behind a chart: the values its axis is marked at, where a column stands and how far it
// goes, how a line goes through its points, and which of the labels under the axis fit. The core
// counts, and the pieces that draw (SlotChart.tsx, ColumnChart.tsx, LineChart.tsx, BarChart.tsx, WeekGrid.tsx, ChartCard.tsx)
// ask here where. Lengths are in pixels.

/** What a chart shows under one name: a day, a week, a month. */
export interface Slot {
  /** Its name in short, under the axis. */
  label: string
  /** The same on two lines, for a slot too narrow for it. */
  stacked?: [string, string]
  /** Its name in full, in the tooltip and in the table. */
  name: string
  /** What to know to read its values, as that it is only a part of a week. */
  note?: string
}

/** The values of one thing over the slots of a chart, one for each; null for a slot that has none. */
export interface Series<Value extends number | null = number | null> {
  name: string
  /**
   * Its colour among the two of the charts (--series-1 and --series-2): the same thing has the same
   * one in every chart. The second has a hatching too, or hollow squares for points on a line, so
   * that the colour never tells them apart alone.
   */
  colour: 1 | 2
  /** Drawn as a line through a point for each value, instead of as columns. */
  line?: true
  values: Value[]
  /** Each value as it is said, where its number alone does not say it: "90% (9 of 10)". */
  words?: string[]
}

/** A series that is drawn as a line, by its type: its sign in the legend and in the tooltip is one too. */
export type LineSeries = Series & { line: true }

/** The value of a series in the slot at `index`, in words. */
export function valueWords({ values, words }: Series, index: number, formatNumber: (value: number) => string): string {
  const value = values[index]
  return words?.[index] ?? (value === null ? '–' : formatNumber(value))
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

/** The steps an axis of shares is marked at, in hundredths. */
const SHARE_STEP = 20

/**
 * The values to mark the axis of shares at, up to 100: from the step at or under `least`, so that
 * the shares of a help desk that keeps most of its times are told apart, and never from above 60.
 */
export function shareTicks(least: number): number[] {
  const foot = Math.min(60, Math.floor(least / SHARE_STEP) * SHARE_STEP)
  return Array.from({ length: (100 - foot) / SHARE_STEP + 1 }, (_, i) => foot + i * SHARE_STEP)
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

/** The steps the hours over a week's grid are written at: every one, or as few as its cells leave room for. */
const HOUR_STEPS = [1, 2, 3, 6]
const HOUR_ROOM = 22

/** At how many hours from one another those over a grid of cells `cell` wide are written, from midnight. */
export const hoursEvery = (cell: number) => HOUR_STEPS.find((step) => step * cell >= HOUR_ROOM) ?? 12

/** How many shades a cell that counts something can have (--heat-1 to --heat-4). */
export const SHADES = 4

/** The shade of a cell of a grid whose fullest cell holds `most`: 0 for none, and never for a few. */
export const shadeOf = (value: number, most: number) => (value === 0 ? 0 : Math.ceil((value / most) * SHADES))

/**
 * Where a key goes from the slot at `from` of `count`: `back` and `on` to the one before and the next,
 * Home and End to the first and the last. Of slots in rows of `across`, `back` and `on` stay on the
 * row, and the up and down arrows go to the one over it and under it. Undefined for another key.
 */
export function slotOnKey(
  key: string, from: number, count: number, { back, on, across }: { back: string; on: string; across?: number },
): number | undefined {
  const last = count - 1
  const [first, end] = across ? [from - (from % across), from - (from % across) + across - 1] : [0, last]
  const to = {
    ...(across && { ArrowUp: from - across, ArrowDown: from + across }),
    [back]: Math.max(first, from - 1), [on]: Math.min(end, from + 1), Home: 0, End: last,
  }[key]
  if (to === undefined) return undefined
  return to < 0 || to > last ? from : to
}

/** The outline of a column that stands on `foot`, its top corners rounded. */
export function columnPath(x: number, foot: number, width: number, height: number): string {
  const top = foot - height
  const round = Math.min(4, width / 2, height)
  const right = x + width
  return `M${x},${foot}V${top + round}Q${x},${top} ${x + round},${top}`
    + `H${right - round}Q${right},${top} ${right},${top + round}V${foot}Z`
}

/** The outline of a bar that starts at `x`, `thick` high from `y` down, its far corners rounded. */
export function barPath(x: number, y: number, length: number, thick: number): string {
  const round = Math.min(4, thick / 2, length)
  const [end, foot] = [x + length, y + thick]
  return `M${x},${y}H${end - round}Q${end},${y} ${end},${y + round}`
    + `V${foot - round}Q${end},${foot} ${end - round},${foot}H${x}Z`
}

/** The most a letter of a name takes, at the size of a chart's words, and what keeps it from its bar. */
const LETTER = 8
const BESIDE_WORDS = 14

const longest = (words: string[]) => LETTER * Math.max(0, ...words.map((word) => word.length)) + BESIDE_WORDS

/**
 * Where the bars of a chart `width` wide start, after the longest of their names, which takes no more
 * than half of it, how long the longest can be, with room for its value after it, and how many letters
 * of a name have room before them.
 */
export function barsIn(width: number, names: string[], values: string[]):
{ left: number; room: number; letters: number } {
  const left = Math.min(width / 2, longest(names))
  return { left, room: Math.max(0, width - left - longest(values)), letters: Math.max(0, Math.floor((left - BESIDE_WORDS) / LETTER)) }
}

/** What a letter takes in a name long enough for wide and narrow ones to even out. */
const USUAL_LETTER = 7

/** The same where each bar is under its name, `left` from the side, for names too long to be beside. */
export const barsUnder = (width: number, left: number, values: string[]): { left: number; room: number; letters: number } =>
  ({ left, room: Math.max(0, width - left - longest(values)), letters: Math.max(0, Math.floor((width - 2 * left) / USUAL_LETTER)) })

/** The name as it is drawn where `letters` have room: one that is longer ends in an ellipsis. */
export const cutName = (name: string, letters: number): string =>
  name.length <= letters ? name : `${name.slice(0, Math.max(0, letters - 1)).trimEnd()}…`

/**
 * The path of a line through the values of a series, each at `x` of its index and `y` of itself: it
 * stops at a slot without a value and goes on from the next that has one, so that nothing is drawn
 * where nothing is known.
 */
export function linePath(values: (number | null)[], x: (index: number) => number, y: (value: number) => number): string {
  return values.map((value, i) => {
    if (value === null) return ''
    return `${(values[i - 1] ?? null) === null ? 'M' : 'L'}${x(i)},${y(value)}`
  }).join('')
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
