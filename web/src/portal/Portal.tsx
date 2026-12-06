// The requesters' portal (ADR 0017): signing in with a link sent by e-mail, then the requester's
// own page. It routes with `#`, as the agents' UI does: a sign-in link opens `#/sign-in/<token>`,
// which the browser keeps to itself, so that no server or proxy logs the token; a ticket is
// `#/tickets/<number>`.
import { useCallback, useEffect, useState, type FormEvent, type ReactNode } from 'react'
import {
  askSignInLink,
  choosePortalLanguage,
  currentRequester,
  followSignInLink,
  getPortalTimeLeft,
  portalSignOut,
  Refused,
  type PortalSession,
} from '../api/client'
import { useI18n } from '../i18n/context'
import { LanguageSwitcher } from '../i18n/LanguageSwitcher'
import { browserLocale, type Locale } from '../i18n/locale'
import { useSessionEnd, type Deadlines, type EndReason } from '../sessionEnd'
import { SessionWarnings } from '../SessionWarnings'
import { ThemeSwitcher } from '../ThemeSwitcher'
import { TicketList, TicketPage, type Shown } from './PortalTickets'
import { ticketInAddress } from './route'

const linkRoute = '#/sign-in/'

/**
 * Whether the person chose a language on the pages before signing in, in this visit. Until they
 * do, the language those pages speak may be another requester's, kept in this browser as on a
 * shared computer: a first sign-in, and the e-mail with a link, take the browser's instead.
 */
let languageChosenHere = false

/** The language a first sign-in and a link's e-mail take: chosen here, else the browser's. */
function requestersLanguage(shown: Locale): Locale {
  return languageChosenHere ? shown : browserLocale()
}

/** The token of the sign-in link the portal was opened with, if any. Only reads. */
function linkTokenInAddress(): string | null {
  const hash = window.location.hash
  return hash.startsWith(linkRoute) && hash.length > linkRoute.length ? hash.slice(linkRoute.length) : null
}

/** Takes the link out of the address, so that it stays neither in the history nor on the screen. */
function dropLinkFromAddress() {
  if (window.location.hash.startsWith(linkRoute)) {
    window.history.replaceState(null, '', window.location.pathname + window.location.search)
  }
}

export function Portal() {
  const { t, locale, setLocale } = useI18n()
  // Read while the address still has it: React may call this twice, which reads the same.
  const [token, setToken] = useState(linkTokenInAddress)
  // undefined: still asking the core; null: nobody signed in. A link to follow shows its page
  // first, whoever is signed in, so the core is not asked then.
  const [requester, setRequester] = useState<PortalSession | null | undefined>(
    () => (linkTokenInAddress() === null ? undefined : null))
  const [unreachable, setUnreachable] = useState(false)
  // The core refused the session: it ended on its own, or was ended; the deadlines say which.
  const { ended, signedOut, left, began, noteDeadlines } = useSessionEnd(setRequester)

  const signedIn = useCallback((session: PortalSession) => {
    // The language kept on the requester wins over this browser's.
    if (session.language !== locale) setLocale(session.language)
    // Whoever signs in next starts again from their browser's language.
    languageChosenHere = false
    began()
    setToken(null)
    setRequester(session)
  }, [locale, setLocale, began])

  // A link opened in a tab the portal is already in changes only the part after the #.
  useEffect(() => {
    dropLinkFromAddress()
    const opened = () => {
      const followed = linkTokenInAddress()
      if (followed === null) return
      dropLinkFromAddress()
      setToken(followed)
      setRequester(null)
    }
    window.addEventListener('hashchange', opened)
    return () => window.removeEventListener('hashchange', opened)
  }, [])

  // Whether someone is signed in, asked once when the portal opens.
  useEffect(() => {
    if (requester !== undefined) return
    currentRequester().then((session) => {
      if (session) signedIn(session)
      else setRequester(null)
    }, () => setUnreachable(true))
  }, [requester, signedIn])

  if (unreachable) {
    return (
      <SignInPanel>
        <p className="error">{t('error.unreachable')}</p>
      </SignInPanel>
    )
  }
  if (requester === undefined) return null
  if (requester === null) {
    if (token !== null) {
      return <FollowLink key={token} token={token} onSignedIn={signedIn} onAskAgain={() => setToken(null)} />
    }
    return <AskLink ended={ended} />
  }
  return <Home requester={requester} onSignedOut={signedOut} onLeft={left} onDeadlines={noteDeadlines} />
}

/** The panel of every page before signing in: the portal's name, the page, then the preferences. */
function SignInPanel({ onSubmit, children }: { onSubmit?: (event: FormEvent) => void; children: ReactNode }) {
  const { t } = useI18n()
  const content = (
    <>
      <h1>{t('portal.title')}</h1>
      {children}
      <div className="preferences">
        <LanguageSwitcher onChoose={() => { languageChosenHere = true }} />
        <ThemeSwitcher />
      </div>
    </>
  )
  return (
    <main className="center">
      {onSubmit ? <form className="sign-in" onSubmit={onSubmit}>{content}</form>
        : <div className="sign-in">{content}</div>}
    </main>
  )
}

/** Why the session ended, as the page asking for a link says it. */
const endedMessages = {
  inactivity: 'portal.ended.inactivity',
  maximum: 'portal.ended.maximum',
} as const

/** Asks for a sign-in link, then says it is on its way. */
function AskLink({ ended }: { ended: EndReason | null }) {
  const { t, locale, errorText } = useI18n()
  const [address, setAddress] = useState('')
  const [sentTo, setSentTo] = useState<string | null>(null)
  const [failed, setFailed] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)

  async function submit(event: FormEvent) {
    event.preventDefault()
    setBusy(true)
    setFailed(null)
    try {
      const outcome = await askSignInLink(address, requestersLanguage(locale))
      if (outcome === 'sent') setSentTo(address.trim())
      else setFailed(t('portal.ask.unavailable'))
    } catch (error) {
      setFailed(error instanceof Refused ? errorText(error) : t('error.unreachable'))
    } finally {
      setBusy(false)
    }
  }

  if (sentTo !== null) {
    return (
      <SignInPanel>
        <h2>{t('portal.sent.heading')}</h2>
        <p role="status">{t('portal.sent.text', { address: sentTo })}</p>
        <button type="button" onClick={() => setSentTo(null)}>{t('portal.sent.another')}</button>
      </SignInPanel>
    )
  }
  return (
    <SignInPanel onSubmit={submit}>
      {ended && <p className="notice" role="status">{t(endedMessages[ended])}</p>}
      <p className="intro">{t('portal.ask.intro')}</p>
      <label>
        {t('portal.ask.address')}
        <input type="email" autoComplete="email" required value={address}
          onChange={(e) => setAddress(e.target.value)} />
      </label>
      {failed && <p className="error" role="alert">{failed}</p>}
      <button type="submit" disabled={busy}>{t('portal.ask.submit')}</button>
    </SignInPanel>
  )
}

/**
 * The page a sign-in link opens. Signing in takes a press of the button, not just opening the
 * link: programs that open the links in mail to check them would otherwise use it up first.
 */
function FollowLink({ token, onSignedIn, onAskAgain }: {
  token: string
  onSignedIn: (session: PortalSession) => void
  onAskAgain: () => void
}) {
  const { t, locale } = useI18n()
  const [outcome, setOutcome] = useState<'refused' | 'unreachable' | null>(null)
  const [busy, setBusy] = useState(false)

  async function submit(event: FormEvent) {
    event.preventDefault()
    setBusy(true)
    setOutcome(null)
    try {
      const session = await followSignInLink(token, requestersLanguage(locale))
      if (session) onSignedIn(session)
      else setOutcome('refused')
    } catch {
      setOutcome('unreachable')
    } finally {
      setBusy(false)
    }
  }

  if (outcome === 'refused') {
    return (
      <SignInPanel>
        <p className="error" role="alert">{t('portal.follow.refused')}</p>
        <button type="button" onClick={onAskAgain}>{t('portal.follow.askAgain')}</button>
      </SignInPanel>
    )
  }
  return (
    <SignInPanel onSubmit={submit}>
      <p className="intro">{t('portal.follow.intro')}</p>
      {outcome === 'unreachable' && <p className="error" role="alert">{t('error.unreachable')}</p>}
      <button type="submit" disabled={busy}>{t('portal.follow.submit')}</button>
    </SignInPanel>
  )
}

/** The ticket the address opens, following the back button and links; null for the list. */
function useTicketInAddress(): number | null {
  const [ticket, setTicket] = useState(() => ticketInAddress(window.location.hash))
  useEffect(() => {
    const moved = () => setTicket(ticketInAddress(window.location.hash))
    window.addEventListener('hashchange', moved)
    return () => window.removeEventListener('hashchange', moved)
  }, [])
  return ticket
}

/**
 * The signed-in requester's page: a bar with who they are and the way out, then their tickets, or
 * the one the address opens.
 */
function Home({ requester, onSignedOut, onLeft, onDeadlines }: {
  requester: PortalSession
  /** The core no longer knows the session. */
  onSignedOut: () => void
  /** The requester signed out. */
  onLeft: () => void
  onDeadlines: (deadlines: Deadlines) => void
}) {
  const { t } = useI18n()
  const name = requester.name ?? requester.address
  const ticket = useTicketInAddress()
  // Kept while the requester opens a ticket and comes back to the list.
  const [shown, setShown] = useState<Shown>('notClosed')

  async function leave() {
    // The session may be gone already: the page asking for a link follows all the same.
    await portalSignOut().catch(() => {})
    onLeft()
  }

  return (
    <div className="portal">
      <header className="portal-bar">
        <p className="wordmark">{t('portal.title')}</p>
        <p className="who">
          <span className="name">{name}</span>
          <span className="customer">{requester.customer}</span>
        </p>
        <div className="preferences">
          {/* Kept on the requester too; if the core misses it, the portal still speaks it here. */}
          <LanguageSwitcher onChoose={(chosen) => void choosePortalLanguage(chosen).catch(() => {})} />
          <ThemeSwitcher />
        </div>
        <div className="leave">
          <button type="button" className="link" onClick={leave}>{t('portal.signOut')}</button>
        </div>
      </header>
      <main>
        <div className="portal-page">
          <SessionWarnings getTimeLeft={getPortalTimeLeft} onDeadlines={onDeadlines} onSignedOut={onSignedOut} />
          {ticket === null ? (
            <>
              <h1>{t('portal.greeting', { name })}</h1>
              <TicketList shown={shown} onShow={setShown} onSignedOut={onSignedOut} />
            </>
          ) : <TicketPage number={ticket} onSignedOut={onSignedOut} />}
        </div>
      </main>
    </div>
  )
}
