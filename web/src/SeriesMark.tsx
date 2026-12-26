// What tells the series of a chart apart: the sign beside a series' name, drawn as its marks are in
// the chart, the hatching that shows the second one's columns apart from the first's in greys too, and
// the points of a line, which are of another shape in the second.
import { useId } from 'react'
import type { Series } from './chart'
import { seriesFill } from './seriesFill'

/** The sign of a series, in the legend and in a tooltip. */
export function SeriesMark({ series: { colour, line } }: { series: Pick<Series, 'colour' | 'line'> }) {
  const hatching = useId()
  if (line) {
    return (
      <svg className="series-mark" width="22" height="10" aria-hidden="true">
        <path className={`series-line-${colour}`} d="M0,5H22" />
        <PointMark colour={colour} x={11} y={5} />
      </svg>
    )
  }
  return (
    <svg className="series-mark" width="14" height="10" aria-hidden="true">
      {colour === 2 && <defs><Hatching id={hatching} /></defs>}
      <rect width="14" height="10" rx="2" {...seriesFill(colour, hatching)} />
    </svg>
  )
}

/** A point of a line: a disc on the first series, a hollow square on the second. */
export function PointMark({ colour, x, y }: { colour: Series['colour']; x: number; y: number }) {
  return colour === 1
    ? <circle className="series-1" cx={x} cy={y} r="3" />
    : <rect className="series-point-2" x={x - 4} y={y - 4} width="8" height="8" />
}

/** The second series' colour with fine cuts across it: each drawing defines its own, under `id`. */
export function Hatching({ id }: { id: string }) {
  return (
    <pattern id={id} width="6" height="6" patternUnits="userSpaceOnUse" patternTransform="rotate(45)">
      <rect className="series-2" width="6" height="6" />
      <rect className="series-cut" width="1.25" height="6" />
    </pattern>
  )
}
