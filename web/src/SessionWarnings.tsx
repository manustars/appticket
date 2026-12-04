// How long the agent's session has left, as the core says, and the warnings before it ends
// (ADR 0013): two minutes before the limit without activity, with a way to stay signed in, and five
// minutes before the maximum from the sign-in, which nothing extends.
import { useCallback, useEffect, useRef, useState } from 'react'
import { getTimeLeft, Unauthorized } from './api/client'
import { useI18n } from './i18n/context'
import { formattingLocale, type Locale } from './i18n/locale'
import { deadlinesFrom, type Deadlines } from './sessionEnd'

/** How often the core is asked, as the lists are refreshed. */
const pollMs = 10_000
const inactivityWarningMs = 2 * 60_000
const maximumWarningMs = 5 * 60_000

/** The hour and minute of `ms`: a warning comes minutes before it, so the day goes without saying. */
const timeOfDay = (locale: Locale, ms: number) =>
  new Intl.DateTimeFormat(formattingLocale(locale), { timeStyle: 'short' }).format(ms)

/** Minutes and seconds, as a countdown shows them. */
const countdown = (ms: number) => {
  const seconds = Math.max(0, Math.ceil(ms / 1000))
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`
}

/**
 * Asks the core how long the session has left, as one of the UI's own refreshes, and warns before
 * it ends. `onDeadlines` gets every answer, for the sign-in page to say why the session ended.
 */
export function SessionWarnings({ onDeadlines, onSignedOut }: {
  onDeadlines: (deadlines: Deadlines) => void
  onSignedOut: () => void
}) {
  const { t, locale } = useI18n()
  const [deadlines, setDeadlines] = useState<Deadlines | null>(null)
  const [now, setNow] = useState(() => Date.now())
  const [busy, setBusy] = useState(false)
  // The deadline already asked about once reached, so that the core is asked once, not every second.
  const askedAtEnd = useRef<number | null>(null)

  const ask = useCallback(async (ownRefresh: boolean) => {
    try {
      const left = await getTimeLeft(ownRefresh)
      const fresh = deadlinesFrom(left, Date.now())
      setDeadlines(fresh)
      onDeadlines(fresh)
    } catch (error) {
      if (error instanceof Unauthorized) onSignedOut()
      // Otherwise the core did not answer: the next poll asks again, and the lists say so.
    }
  }, [onDeadlines, onSignedOut])

  useEffect(() => {
    const first = setTimeout(() => void ask(true), 0)
    const timer = setInterval(() => void ask(true), pollMs)
    return () => {
      clearTimeout(first)
      clearInterval(timer)
    }
  }, [ask])

  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 1000)
    return () => clearInterval(timer)
  }, [])

  // Once a deadline passes, the core is asked at once, so that the sign-in page follows without
  // waiting for the next poll; unless the agent did something meanwhile, it says the session ended.
  const end = deadlines && Math.min(deadlines.inactivity, deadlines.maximum)
  useEffect(() => {
    if (end === null || now < end || askedAtEnd.current === end) return
    askedAtEnd.current = end
    void ask(true)
  }, [end, now, ask])

  async function staySignedIn() {
    setBusy(true)
    try {
      // Asked without the header, this is the agent's activity, which the core counts.
      await ask(false)
    } finally {
      setBusy(false)
    }
  }

  if (!deadlines) return null
  const maximumLeft = deadlines.maximum - now
  const inactivityLeft = deadlines.inactivity - now
  // The limit without activity matters only when it comes before the maximum.
  const inactivitySoon = inactivityLeft <= inactivityWarningMs && deadlines.inactivity < deadlines.maximum
  const maximumSoon = maximumLeft <= maximumWarningMs
  if (!inactivitySoon && !maximumSoon) return null
  return (
    <div className="warning session-ending" role="alert">
      {inactivitySoon && (
        <p>
          {t('session.inactivitySoon', { left: countdown(inactivityLeft) })}{' '}
          <button type="button" onClick={() => void staySignedIn()} disabled={busy}>
            {t('session.staySignedIn')}
          </button>
        </p>
      )}
      {maximumSoon && (
        <p>{t('session.maximumSoon', { time: timeOfDay(locale, deadlines.maximum) })}</p>
      )}
    </div>
  )
}
