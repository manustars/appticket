// A count box: a number under what it counts, with a line under it if any, in a row of them
// (.count-boxes in index.css). One that narrows what is shown below it is a button, pressed while it
// does.
import type { ReactNode } from 'react'

interface Props {
  /** What is counted. */
  label: ReactNode
  /** The count, already formatted for the language. */
  value: ReactNode
  /** A line under the count: its change, or what it is of. */
  line?: ReactNode
  /**
   * What the count asks for: attention soon (`warn`) or now (`danger`). The label says what is
   * counted, so the colour never says it alone.
   */
  tone?: 'warn' | 'danger'
  /** Nothing is counted: the box is quiet, whatever its tone. */
  empty?: boolean
  /** Pressing the box, which makes it a button; `pressed` says whether it is the choice shown. */
  onPress?: () => void
  pressed?: boolean
  disabled?: boolean
}

export function CountBox({ label, value, line, tone, empty = false, onPress, pressed = false, disabled = false }: Props) {
  const classes = ['count-box', !empty && tone, empty && 'none'].filter(Boolean).join(' ')
  const content = (
    <>
      <span className="count-label">{label}</span>
      <span className="count-value">{value}</span>
      {line && <span className="count-line">{line}</span>}
    </>
  )
  if (!onPress) return <div className={classes}>{content}</div>
  return (
    <button type="button" className={classes} aria-pressed={pressed} disabled={disabled} onClick={onPress}>
      {content}
    </button>
  )
}
