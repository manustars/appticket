// A day in a pill, its label inside before it: the compact select's twin for a date
// (.compact-select in index.css), in the row of filters above a list or figures.
import type { ReactNode } from 'react'

interface Props {
  label: ReactNode
  /** As a date field writes it, `YYYY-MM-DD`; empty for none. */
  value: string
  onChange: (value: string) => void
  /** The first and the last day the browser offers. */
  min?: string
  max?: string
  invalid?: boolean
  /** The id of the words that say what is wrong with it. */
  describedBy?: string
}

export function CompactDate({ label, value, onChange, min, max, invalid, describedBy }: Props) {
  return (
    <label className="compact-select">
      <span>{label}</span>
      <input type="date" value={value} min={min} max={max} aria-invalid={invalid} aria-describedby={describedBy}
        onChange={(e) => onChange(e.target.value)} />
    </label>
  )
}
