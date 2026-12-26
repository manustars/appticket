// What fills the marks of a series, in a chart and beside its name (SeriesMark.tsx).
import type { Series } from './chart'

/** Its colour, or the hatching of the second one, which the drawing defines under the id `hatching`. */
export const seriesFill = (colour: Series['colour'], hatching: string) =>
  colour === 1 ? { className: 'series-1' } : { fill: `url(#${hatching})` }
