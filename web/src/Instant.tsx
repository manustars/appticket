// An instant shown in short, with its exact date and time within reach of a mouse, a finger and the
// keyboard alike: live details' "2 hours ago" and the lists' "14:05".
import { useState, type MouseEvent } from 'react'
import { shortTime } from './dates'
import { useI18n } from './i18n/context'
import { useNow } from './useNow'

/**
 * An instant shown as `children`, in short, that shows its exact date and time instead when it is
 * pressed, by a click, a tap or the keyboard, and in short again when pressed once more; a mouse
 * also finds it on hover. Screen readers hear the exact time as its description. The press stays
 * with the instant: a row that opens on a click, as the ticket list's, does not open.
 */
export function Instant({ at, children }: { at: string; children: string }) {
  const { formatTime } = useI18n()
  const [exact, setExact] = useState(false)
  const full = formatTime(at)
  function press(event: MouseEvent) {
    event.stopPropagation()
    setExact(!exact)
  }
  return (
    <button type="button" className="instant" title={full} onClick={press}>
      <time dateTime={at}>{exact ? full : children}</time>
    </button>
  )
}

/**
 * An instant as lists show it, by shortTime. Kept current, so that a list left open overnight no
 * longer reads yesterday's times as today's.
 */
export function ShortInstant({ at }: { at: string }) {
  const { locale } = useI18n()
  const now = useNow(true)
  return <Instant at={at}>{shortTime(at, now, locale)}</Instant>
}
