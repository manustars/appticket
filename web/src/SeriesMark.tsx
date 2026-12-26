// What tells the series of a chart apart: the sign beside a series' name, filled as its marks are in
// the chart, and the hatching that shows the second one apart from the first in greys too.
import { useId } from 'react'
import type { Series } from './chart'
import { seriesFill } from './seriesFill'

/** The sign of a series, in the legend and in a tooltip. */
export function SeriesMark({ colour }: { colour: Series['colour'] }) {
  const hatching = useId()
  return (
    <svg className="series-mark" width="14" height="10" aria-hidden="true">
      {colour === 2 && <defs><Hatching id={hatching} /></defs>}
      <rect width="14" height="10" rx="2" {...seriesFill(colour, hatching)} />
    </svg>
  )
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
