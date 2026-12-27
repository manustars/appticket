// Where something with a time to respect stands, as an icon beside the words that say it: a deadline of
// a ticket, or an inbox message by the inbox time limit.

const paths = {
  /** A clock: there is time. */
  running: 'M8 4.5V8l2.3 1.6',
  /** A triangle with an exclamation mark: little time is left. */
  near: 'M8 2 14.5 13.5H1.5ZM8 6.5v3M8 11.6v0',
  /** An exclamation mark in a ring: it was due. */
  past: 'M8 4.8v3.8M8 11.2v0',
  /** Two bars in a ring: its time is stopped. */
  stopped: 'M6.4 5.8v4.4M9.6 5.8v4.4',
  /** A tick in a ring: it was done in time. */
  met: 'M5.3 8.3 7.2 10.2 10.8 6',
} as const

export function StandingIcon({ standing }: { standing: keyof typeof paths }) {
  return (
    <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true" focusable="false" fill="none"
      stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round">
      {standing !== 'near' && <circle cx="8" cy="8" r="6.3" />}
      <path d={paths[standing]} />
    </svg>
  )
}
