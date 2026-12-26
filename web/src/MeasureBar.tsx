// A measure bar: how much of a whole a value is (.measure-bar in index.css), in the colour of the
// state of the measure it is in, with a mark at what it is measured against if anything. It only
// draws what the text beside it says, so it is hidden from screen readers.
import type { CSSProperties } from 'react'

// The places depend on data: set as custom properties from code, which the pages' content security
// policy allows, where it allows no style attribute written in the markup.
const at = (name: '--fill' | '--mark', part: number) =>
  ({ [name]: Number.isFinite(part) ? Math.min(1, Math.max(0, part)) : 0 }) as CSSProperties

/**
 * `fill` is the part filled, from 0 to 1, and `mark` where the mark is; what is outside is drawn as
 * the nearest end, what is no number as empty.
 */
export function MeasureBar({ fill, mark }: { fill: number; mark?: number }) {
  const bar = (
    <span className="measure-bar" aria-hidden="true">
      <span style={at('--fill', fill)} />
    </span>
  )
  if (mark === undefined) return bar
  return <span className="marked-bar">{bar}<span className="measure-mark" style={at('--mark', mark)} aria-hidden="true" /></span>
}
