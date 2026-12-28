// A compact select: a choice among many in one pill, its label inside before the value chosen
// (.compact-select in index.css). For the filters above a list and the open ticket's controls,
// where a field with its label over it would take a line of its own.
import type { KeyboardEvent, ReactNode, SyntheticEvent } from 'react'

interface Props {
  label: ReactNode
  /** What the select is called where the label in sight does not say it by itself. */
  name?: string
  value: string
  onChange: (value: string) => void
  disabled?: boolean
  /**
   * While a change is on its way nothing can be chosen, but the select keeps the keyboard's focus,
   * which it would lose if disabled.
   */
  busy?: boolean
  /** The id of a hint about the select, or about an option that cannot be chosen. */
  describedBy?: string
  /** A value that asks for attention: tinted, and with `strong` outlined too. */
  attention?: 'plain' | 'strong'
  /** The select's options. */
  children: ReactNode
}

export function CompactSelect({ label, name, value, onChange, disabled, busy = false, describedBy, attention, children }: Props) {
  const hold = (event: SyntheticEvent) => { if (busy) event.preventDefault() }
  // Only what the select itself answers: the browser's shortcuts and function keys go through, but
  // for those that open its list, F4 and an arrow with Alt.
  const holdKey = (event: KeyboardEvent) => {
    const { key } = event
    const opens = key === 'F4' || key === 'ArrowUp' || key === 'ArrowDown'
    const passes = key === 'Tab' || event.ctrlKey || event.metaKey || event.altKey || /^F\d+$/.test(key)
    if (opens || !passes) hold(event)
  }
  return (
    <label className={attention ? `compact-select attention ${attention}` : 'compact-select'}>
      <span>{label}</span>
      <select aria-label={name} value={value} disabled={disabled} aria-disabled={busy || undefined} aria-describedby={describedBy}
        onMouseDown={hold} onKeyDown={holdKey} onChange={(e) => { if (!busy) onChange(e.target.value) }}>
        {children}
      </select>
    </label>
  )
}
