// A filter's choices as a row of pills: the agents' ticket list and the portal's.
import { useId, type ReactNode } from 'react'

/** A filter's choices as a row of pills, named by the filter's label. */
export function Pills({ label, children }: { label: string; children: ReactNode }) {
  const id = useId()
  return (
    <div className="filter-pills">
      <span id={id}>{label}</span>
      <div role="group" aria-labelledby={id}>{children}</div>
    </div>
  )
}

/**
 * One choice of a filter, pressed when it is the one shown. Without `onPress` it is what an
 * address asks for that no pill offers (one state, an agent, an asset): shown pressed so the list
 * says what narrows it, and inert, since only the other pills change it.
 */
export function Pill({ pressed, onPress, children }: { pressed: boolean; onPress?: () => void; children: ReactNode }) {
  return (
    <button type="button" className="pill" aria-pressed={pressed} aria-disabled={onPress ? undefined : true}
      onClick={onPress}>
      {children}
    </button>
  )
}
