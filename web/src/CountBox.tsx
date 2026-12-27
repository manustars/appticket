// A count box: a number under what it counts, with a line under it if any, in a row of them
// (.count-boxes in index.css). One that narrows what is shown below it is a button, pressed while it
// does; one that leads to what it counts is a link.
import type { ReactNode } from 'react'

interface Counted {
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
}

interface Button {
  /** Pressing the box, which makes it a button; `pressed` says whether it is the choice shown. */
  onPress?: () => void
  pressed?: boolean
  disabled?: boolean
  href?: never
}

interface Link {
  /** The page of what is counted, which makes the box a link to it. */
  href: string
  onPress?: never
  pressed?: never
  disabled?: never
}

type Props = Counted & (Button | Link)

export function CountBox({ label, value, line, tone, empty = false, onPress, pressed = false, disabled = false, href }: Props) {
  const classes = ['count-box', !empty && tone, empty && 'none'].filter(Boolean).join(' ')
  const content = (
    <>
      <span className="count-label">{label}</span>
      <span className="count-value">{value}</span>
      {line && <span className="count-line">{line}</span>}
    </>
  )
  if (href) return <a className={classes} href={href}>{content}</a>
  if (!onPress) return <div className={classes}>{content}</div>
  return (
    <button type="button" className={classes} aria-pressed={pressed} disabled={disabled} onClick={onPress}>
      {content}
    </button>
  )
}
