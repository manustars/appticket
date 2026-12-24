// A compact select: a choice among many in one pill, its label inside before the value chosen
// (.compact-select in index.css). For the filters above a list, where a field with its label over
// it would take a line of its own.
import type { ReactNode } from 'react'

interface Props {
  label: string
  value: string
  onChange: (value: string) => void
  disabled?: boolean
  /** The select's options. */
  children: ReactNode
}

export function CompactSelect({ label, value, onChange, disabled, children }: Props) {
  return (
    <label className="compact-select">
      <span>{label}</span>
      <select value={value} disabled={disabled} onChange={(e) => onChange(e.target.value)}>{children}</select>
    </label>
  )
}
