// A segmented control: a few choices side by side in one outline, one of them pressed (.segmented
// in index.css). For choosing how what is shown is read (by whom, in which order), or one of two
// or three values of a form, saved with its button; a filter's choices that can be many are pills
// (Pills.tsx).

export interface Segment<T extends string> {
  value: T
  label: string
  disabled?: boolean
}

interface Props<T extends string> {
  /** What is chosen, for screen readers. */
  label: string
  segments: Segment<T>[]
  value: T
  onChange: (value: T) => void
}

export function Segmented<T extends string>({ label, segments, value, onChange }: Props<T>) {
  return (
    <div className="segmented" role="group" aria-label={label}>
      {segments.map((s) => (
        <button key={s.value} type="button" aria-pressed={s.value === value} disabled={s.disabled}
          onClick={() => onChange(s.value)}>
          {s.label}
        </button>
      ))}
    </div>
  )
}
