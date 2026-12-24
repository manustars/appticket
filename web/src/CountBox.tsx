// A count box: a number under what it counts, in a row of them (.count-boxes in index.css). One
// that narrows what is shown below it is a button, pressed while it does.
import type { ReactNode } from 'react'

interface Props {
  /** What is counted. */
  label: ReactNode
  /** The count, already formatted for the language. */
  value: ReactNode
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

export function CountBox({ label, value, tone, empty = false, onPress, pressed = false, disabled = false }: Props) {
  const classes = ['count-box', !empty && tone, empty && 'none'].filter(Boolean).join(' ')
  const content = (
    <>
      <span className="count-label">{label}</span>
      <span className="count-value">{value}</span>
    </>
  )
  if (!onPress) return <div className={classes}>{content}</div>
  return (
    <button type="button" className={classes} aria-pressed={pressed} disabled={disabled} onClick={onPress}>
      {content}
    </button>
  )
}
