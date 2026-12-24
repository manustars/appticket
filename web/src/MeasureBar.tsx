// A measure bar: how much of a whole a value is (.measure-bar in index.css). It only draws what the
// text beside it says, so it is hidden from screen readers.
import type { CSSProperties } from 'react'

interface Props {
  /** The part filled, from 0 to 1; what is outside is drawn as the nearest end, what is no number as empty. */
  fill: number
  /** The state the fill is coloured by, when the bar is not inside something that has one. */
  state?: 'ok' | 'warning' | 'problem'
}

export function MeasureBar({ fill, state }: Props) {
  // The width depends on data: set as a custom property from code, which the pages' content
  // security policy allows, where it allows no style attribute written in the markup.
  const style = { '--fill': Number.isFinite(fill) ? Math.min(1, Math.max(0, fill)) : 0 } as CSSProperties
  return (
    <span className={state ? `measure-bar state-${state}` : 'measure-bar'} aria-hidden="true">
      <span style={style} />
    </span>
  )
}
