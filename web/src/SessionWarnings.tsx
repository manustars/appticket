// How long the session has left, an agent's or a requester's in the portal, as the core says, and
// the warnings before it ends (ADR 0013): two minutes before the limit without activity, with a way
// to stay signed in, and five minutes before the maximum from the sign-in, which nothing extends.
import { useCallback, useEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { Unauthorized, type OwnRefresh, type TimeLeft } from './api/client'
import { useDialogSlot } from './dialogSlot'
import { useI18n } from './i18n/context'
import { formattingLocale, type Locale } from './i18n/locale'
import { deadlinesFrom, type Deadlines } from './sessionEnd'
import { usePoll } from './usePoll'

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
 * Asks the core how long the session has left with `getTimeLeft`, as one of the UI's own refreshes,
 * and warns before it ends. `onDeadlines` gets every answer, for the sign-in page to say why the
 * session ended.
 */
export function SessionWarnings({ getTimeLeft, onDeadlines, onSignedOut }: {
  getTimeLeft: (ownRefresh: OwnRefresh) => Promise<TimeLeft>
  onDeadlines: (deadlines: Deadlines) => void
  onSignedOut: () => void
}) {
  const { t, locale } = useI18n()
  const [deadlines, setDeadlines] = useState<Deadlines | null>(null)
  const [now, setNow] = useState(() => Date.now())
  const [busy, setBusy] = useState(false)
  const dialog = useDialogSlot()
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
  }, [getTimeLeft, onDeadlines, onSignedOut])

  useEffect(() => {
    // The desk opening asks too, as one of the UI's own requests: its lists already count as the
    // agent's activity.
    const first = setTimeout(() => void ask(true), 0)
    return () => clearTimeout(first)
  }, [ask])
  usePoll(ask)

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
    if (busy) return
    setBusy(true)
    try {
      // Asked without the header, this is the agent's activity, which the core counts.
      await ask(false)
    } finally {
      setBusy(false)
    }
  }

  const inactivityLeft = deadlines ? deadlines.inactivity - now : Infinity
  // The limit without activity matters only when it comes before the maximum.
  const inactivitySoon = deadlines !== null && inactivityLeft <= inactivityWarningMs
    && deadlines.inactivity < deadlines.maximum
  const maximumSoon = deadlines !== null && deadlines.maximum - now <= maximumWarningMs
  // Always there, so that a screen reader announces once the sentences that appear in its live
  // region; the countdown, which changes every second, stays out of it.
  const warnings = (
    <div className={inactivitySoon || maximumSoon ? 'warning session-ending' : undefined}>
      <div role="status">
        {inactivitySoon && <p>{t('session.inactivitySoon')}</p>}
        {maximumSoon && deadlines && (
          <p>{t('session.maximumSoon', { time: timeOfDay(locale, deadlines.maximum) })}</p>
        )}
      </div>
      {inactivitySoon && (
        <p>
          {t('session.timeLeft', { left: countdown(inactivityLeft) })}{' '}
          {/* Not disabled while the core answers, which would take the focus from it. */}
          <button type="button" onClick={() => void staySignedIn()} aria-disabled={busy}>
            {t('session.staySignedIn')}
          </button>
        </p>
      )}
    </div>
  )
  // In the open dialog, if there is one: the page under it can be neither heard nor pressed.
  return dialog ? createPortal(warnings, dialog) : warnings
}
