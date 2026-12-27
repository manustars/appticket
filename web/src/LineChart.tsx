// A chart of lines over time: for each series a line with a point for each slot that has a value. Of
// counts, on an axis from zero; or of shares, on one of hundredths, and across them the share they
// are measured against, with its words.
import { countTicks, linePath, shareTicks, type LineSeries, type Slot } from './chart'
import { useI18n } from './i18n/context'
import { PointMark } from './SeriesMark'
import { SlotChart } from './SlotChart'

/** Half of what a point takes, with some room. */
const HALF_POINT = 6
/** The room the words of the line across take above it. */
const WORDS_ROOM = 20

/** `against`: of shares, the one they are measured against, in hundredths, and how it is said. */
export function LineChart({ name, series, slots, against }: {
  name: string
  series: LineSeries[]
  slots: Slot[]
  against?: { percent: number; words: string }
}) {
  const { formatNumber } = useI18n()
  const known = series.flatMap(({ values }) => values).filter((value) => value !== null)
  const axis = against
    ? {
        name: `${name}. ${against.words}`,
        ticks: shareTicks(Math.min(against.percent, ...known)),
        tickWords: (value: number) => `${formatNumber(value)}%`,
      }
    : { name, ticks: countTicks(Math.max(0, ...known)), tickWords: formatNumber }
  // The first series is drawn last: its points show inside the second's where the two are the same.
  const drawn = [...series].reverse()
  return (
    <SlotChart {...axis} series={series} slots={slots}
      extent={(band) => ({ start: band / 2 - HALF_POINT, end: band / 2 + HALF_POINT })}
      over={({ left, right, band, start, y }) => {
        const x = (i: number) => start(i) + band / 2
        const at = against ? y(against.percent) : 0
        return (
          <>
            {against && <line className="chart-against" x1={left} x2={right} y1={at} y2={at} />}
            {drawn.map((s) => (
              <g key={s.name}>
                <path className={`series-line-${s.colour}`} d={linePath(s.values, x, y)} />
                {s.values.map((value, i) => value !== null && (
                  <PointMark key={slots[i].name} colour={s.colour} x={x(i)} y={y(value)} />
                ))}
              </g>
            ))}
            {/* Above its line, or under it where that is at the top of the chart; over the series, or
                they would strike its digits. The points it covers are in the tooltip and the table. */}
            {against && (
              <text className="chart-against-words" x={right} y={at < WORDS_ROOM ? at + 16 : at - 6} textAnchor="end">
                {against.words}
              </text>
            )}
          </>
        )
      }} />
  )
}
