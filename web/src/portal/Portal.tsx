// The requesters' portal (ADR 0017): signing in with a link sent by e-mail, or through the identity
// provider for requesters when there is one, then the requester's own page. It routes with `#`, as
// the agents' UI does: a sign-in link opens `#/sign-in/<token>`, which the browser keeps to itself,
// so that no server or proxy logs the token; a ticket is `#/tickets/<number>`, and the form of a
// new one `#/tickets/new`.
import { useCallback, useEffect, useId, useState, type FormEvent, type ReactNode } from 'react'
import {
  askSignInLink,
  choosePortalLanguage,
  currentRequester,
  followSignInLink,
  getPortalTimeLeft,
  listPortalTickets,
  notFromOwnPages,
  portalIdentityProviderSignIn,
  portalSignInOptions,
  portalSignOut,
  Refused,
  type PortalSession,
} from '../api/client'
import { useI18n } from '../i18n/context'
import { LanguageSwitcher } from '../i18n/LanguageSwitcher'
import { browserLocale, type Locale } from '../i18n/locale'
import { notClosed, useHash } from '../route'
import { useSessionEnd, type Deadlines, type EndReason } from '../sessionEnd'
import { SessionWarnings } from '../SessionWarnings'
import { ThemeSwitcher } from '../ThemeSwitcher'
import { Toasts } from '../Toast'
import { useKeyboardPlace } from '../useKeyboardPlace'
import { useSignOut } from '../useSignOut'
import { WaitingButton } from '../WaitingButton'
import { NewPortalTicket } from './NewPortalTicket'
import { Tickets, type ListFilter, type OfCustomer } from './PortalTickets'
import { newTicketInAddress, ticketInAddress } from './route'
import { waysIn } from './waysIn'
import { createWritings } from './writings'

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

/** The token of the sign-in link in the address after the #, if any. */
function linkTokenIn(hash: string): string | null {
  return hash.startsWith(linkRoute) && hash.length > linkRoute.length ? hash.slice(linkRoute.length) : null
}

/** The token of the sign-in link the portal was opened with, if any. Only reads. */
function linkTokenInAddress(): string | null {
  return linkTokenIn(window.location.hash)
}

/** Takes the link out of the address, so that it stays neither in the history nor on the screen. */
function dropLinkFromAddress() {
  if (window.location.hash.startsWith(linkRoute)) {
    window.history.replaceState(null, '', window.location.pathname + window.location.search)
  }
}

/**
 * Why a sign-in through the identity provider did not open a session, as the core says it: the
 * help desk refused the person, whichever rule refused them, or the sign-in itself did not work.
 * Each message offers a link by e-mail instead; the second set, for when the e-mail link is off,
 * does not.
 */
const providerErrors = {
  refused: 'portal.provider.refused',
  failed: 'portal.provider.failed',
} as const
const providerErrorsWithoutLink = {
  refused: 'portal.provider.refusedWithoutLink',
  failed: 'portal.provider.failedWithoutLink',
} as const
type ProviderError = keyof typeof providerErrors

/** The reason the core sent the browser back to the sign-in page with, if any. Only reads. */
function providerErrorInAddress(): ProviderError | null {
  const reason = new URLSearchParams(window.location.search).get('sign_in_error')
  if (reason === null) return null
  return reason in providerErrors ? (reason as ProviderError) : 'failed'
}

/** Takes the reason out of the address, so that a reload or a later sign-in page drops it. */
function dropProviderErrorFromAddress() {
  const params = new URLSearchParams(window.location.search)
  if (!params.has('sign_in_error')) return
  params.delete('sign_in_error')
  const query = params.toString()
  window.history.replaceState(null, '', window.location.pathname + (query ? `?${query}` : '') + window.location.hash)
}

export function Portal() {
  const { t, locale, setLocale } = useI18n()
  // Read while the address still has it: React may call this twice, which reads the same.
  const [token, setToken] = useState(linkTokenInAddress)
  // undefined: still asking the core; null: nobody signed in. A link to follow shows its page
  // first, whoever is signed in, so the core is not asked then.
  const [requester, setRequester] = useState<PortalSession | null | undefined>(
    () => (linkTokenInAddress() === null ? undefined : null))
  // A link that did not sign in led here to ask for a new one.
  const [askingAgain, setAskingAgain] = useState(false)
  const [unreachable, setUnreachable] = useState(false)
  // Read while the address still has it: React may call this twice, which reads the same.
  const [providerError] = useState(providerErrorInAddress)
  useEffect(() => { dropProviderErrorFromAddress() }, [])
  // The core refused the session: it ended on its own, or was ended; the deadlines say which.
  const { ended, signedOut, left, began, noteDeadlines } = useSessionEnd(setRequester)

  const signedIn = useCallback((session: PortalSession) => {
    // The language kept on the requester wins over this browser's.
    if (session.language !== locale) setLocale(session.language)
    // Whoever signs in next starts again from their browser's language.
    languageChosenHere = false
    began()
    setToken(null)
    setAskingAgain(false)
    setRequester(session)
  }, [locale, setLocale, began])

  // The address after the #: a sign-in link, a ticket, or the list.
  const hash = useHash()
  // A link opened in a tab the portal is already in changes only the part after the #: its page
  // shows, whoever is signed in. The link the portal was opened with is already in `token`.
  const [lastHash, setLastHash] = useState(hash)
  if (hash !== lastHash) {
    setLastHash(hash)
    const followed = linkTokenIn(hash)
    if (followed !== null) {
      setToken(followed)
      setRequester(null)
    }
  }
  useEffect(() => { dropLinkFromAddress() }, [hash])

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
      return <FollowLink key={token} token={token} onSignedIn={signedIn} onAskAgain={() => {
        setToken(null)
        setAskingAgain(true)
      }} />
    }
    return <AskLink ended={ended} providerError={providerError} askingAgain={askingAgain} />
  }
  // The toasts go with the page: none about a ticket is left on, or comes to, the
  // sign-in page once the requester is signed out.
  return (
    <Toasts>
      <Home requester={requester} ticket={ticketInAddress(hash)} newTicket={newTicketInAddress(hash)}
        onSignedOut={signedOut} onLeft={left}
        onDeadlines={noteDeadlines} />
    </Toasts>
  )
}

/** The card of every page before signing in: the portal's name, the page, then the preferences. */
function SignInPanel({ onSubmit, children }: { onSubmit?: (event: FormEvent) => void; children?: ReactNode }) {
  const { t } = useI18n()
  return (
    <main className="center">
      {/* A form also with nothing to send, so that it is the same one, and the preferences in it,
          when what is above them changes. */}
      <form className="sign-in" onSubmit={onSubmit ?? ((event) => event.preventDefault())}>
        <h1>{t('portal.title')}</h1>
        {children}
        <div className="preferences">
          <LanguageSwitcher onChoose={() => { languageChosenHere = true }} />
          <ThemeSwitcher />
        </div>
      </form>
    </main>
  )
}

/**
 * Why the session ended, as the page asking for a link says it; the second set, for when the
 * e-mail link is off, points to the identity provider instead.
 */
const endedMessages = {
  inactivity: 'portal.ended.inactivity',
  maximum: 'portal.ended.maximum',
} as const
const endedMessagesWithoutLink = {
  inactivity: 'portal.ended.inactivityWithoutLink',
  maximum: 'portal.ended.maximumWithoutLink',
} as const

/** The identity provider's way in, the only one, so filled, when the e-mail link is off. */
function ProviderButton({ id, label, only }: { id: string; label: string; only: boolean }) {
  const { t, locale } = useI18n()
  return (
    <a id={id} className={only ? 'button provider only' : 'button provider'}
      href={portalIdentityProviderSignIn(requestersLanguage(locale))}>
      {t('signIn.with', { provider: label })}
    </a>
  )
}

/**
 * Asks for a sign-in link, then says it is on its way; beside it, the identity provider for
 * requesters, when the help desk has one. With the e-mail link off, only the provider. The card is
 * there at once; the ways in, and the words that name them, wait for the core to say which there are.
 */
function AskLink({ ended, providerError, askingAgain }: {
  ended: EndReason | null
  providerError: ProviderError | null
  /** Asked for by a press on the page before, whose keyboard goes on to the address. */
  askingAgain: boolean
}) {
  const { t, locale, errorText } = useI18n()
  const id = useId()
  const placeKeyboard = useKeyboardPlace()
  const [address, setAddress] = useState('')
  const [sentTo, setSentTo] = useState<string | null>(null)
  const [startAtAddress, setStartAtAddress] = useState(askingAgain)
  const [failed, setFailed] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  // Shown until the person tries again.
  const [shownProviderError, setShownProviderError] = useState(providerError)
  // undefined: still asking the core; null: no answer.
  const [options, setOptions] = useState<Awaited<ReturnType<typeof portalSignInOptions>> | null | undefined>(undefined)

  useEffect(() => {
    let gone = false
    portalSignInOptions().then(
      (answer) => { if (!gone) setOptions(answer) },
      () => { if (!gone) setOptions(null) })
    return () => { gone = true }
  }, [])

  async function submit(event: FormEvent) {
    event.preventDefault()
    const from = document.activeElement
    const goOnAt = (next: string) => { if (from) placeKeyboard(from, `${id}-${next}`) }
    setBusy(true)
    setFailed(null)
    setShownProviderError(null)
    try {
      const outcome = await askSignInLink(address, requestersLanguage(locale))
      if (outcome === 'sent') {
        setSentTo(address.trim())
        goOnAt('sent')
      } else if (outcome === 'off') {
        // Switched off since the page asked: it goes on to offer what is left, and says why with it.
        const left = await portalSignInOptions().catch(() => options)
        setOptions(left)
        setFailed(t('portal.ask.off'))
        goOnAt('provider')
      } else setFailed(t('portal.ask.unavailable'))
    } catch (error) {
      setFailed(error instanceof Refused ? errorText(error) : t('error.unreachable'))
    } finally {
      setBusy(false)
    }
  }

  if (sentTo !== null) {
    return (
      <SignInPanel>
        <h2 id={`${id}-sent`} className="page-start" tabIndex={-1}>{t('portal.sent.heading')}</h2>
        <p role="status">{t('portal.sent.text', { address: sentTo })}</p>
        <button type="button" onClick={() => {
          setSentTo(null)
          setStartAtAddress(true)
        }}>{t('portal.sent.another')}</button>
      </SignInPanel>
    )
  }
  const ways = waysIn(options)
  if (ways === null) return <SignInPanel />
  const errors = ways.emailLink ? providerErrors : providerErrorsWithoutLink
  const ends = ways.emailLink ? endedMessages : endedMessagesWithoutLink
  const refusal = failed && <p className="error" role="alert">{failed}</p>
  return (
    <SignInPanel onSubmit={ways.emailLink ? submit : undefined}>
      {ended && !shownProviderError && <p className="notice" role="status">{t(ends[ended])}</p>}
      {shownProviderError && <p className="error" role="alert">{t(errors[shownProviderError])}</p>}
      {!ways.emailLink && (refusal || <p className="intro">{t('portal.provider.intro')}</p>)}
      {ways.provider !== null && <ProviderButton id={`${id}-provider`} label={ways.provider} only={!ways.emailLink} />}
      {ways.emailLink && (
        <>
          {ways.provider !== null && <p className="hint">{t('portal.ask.orLink')}</p>}
          <p className="intro">{t('portal.ask.intro')}</p>
          <label>
            {t('portal.ask.address')}
            <input type="email" autoComplete="email" required value={address} readOnly={busy} autoFocus={startAtAddress}
              onChange={(e) => setAddress(e.target.value)} />
          </label>
          {refusal}
          <WaitingButton type="submit" busy={busy}>{t('portal.ask.submit')}</WaitingButton>
        </>
      )}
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
  const id = useId()
  const placeKeyboard = useKeyboardPlace()
  const [outcome, setOutcome] = useState<'refused' | 'notFromOwnPages' | 'unreachable' | null>(null)
  const [busy, setBusy] = useState(false)
  // The identity provider's label when the e-mail link is off, so the only way in, as the core
  // says it once the link is refused; null otherwise.
  const [onlyProvider, setOnlyProvider] = useState<string | null>(null)

  async function submit(event: FormEvent) {
    event.preventDefault()
    const from = document.activeElement
    setBusy(true)
    setOutcome(null)
    try {
      const session = await followSignInLink(token, requestersLanguage(locale))
      if (session) onSignedIn(session)
      else {
        // Without the options, the refusal offers a new link, as it does with the link on.
        const options = await portalSignInOptions().catch(() => null)
        const ways = waysIn(options)
        setOnlyProvider(ways && !ways.emailLink ? ways.provider : null)
        setOutcome('refused')
        if (from) placeKeyboard(from, `${id}-next`)
      }
    } catch (error) {
      setOutcome(notFromOwnPages(error) ? 'notFromOwnPages' : 'unreachable')
    } finally {
      setBusy(false)
    }
  }

  if (outcome === 'refused' && onlyProvider !== null) {
    return (
      <SignInPanel>
        <p className="error" role="alert">{t('portal.follow.refusedWithoutLink')}</p>
        <ProviderButton id={`${id}-next`} label={onlyProvider} only />
      </SignInPanel>
    )
  }
  if (outcome === 'refused') {
    return (
      <SignInPanel>
        <p className="error" role="alert">{t('portal.follow.refused')}</p>
        <button type="button" className="primary" id={`${id}-next`} onClick={onAskAgain}>{t('portal.follow.askAgain')}</button>
      </SignInPanel>
    )
  }
  return (
    <SignInPanel onSubmit={submit}>
      <p className="intro">{t('portal.follow.intro')}</p>
      {outcome === 'notFromOwnPages' && <p className="error" role="alert">{t('error.notFromOwnPages')}</p>}
      {outcome === 'unreachable' && <p className="error" role="alert">{t('error.unreachable')}</p>}
      <WaitingButton type="submit" busy={busy}>{t('portal.follow.submit')}</WaitingButton>
    </SignInPanel>
  )
}

/**
 * The signed-in requester's page: a bar with who they are and the way out, then their tickets with
 * the one the address opens, or the form of a new one.
 */
function Home({ requester, ticket, newTicket, onSignedOut, onLeft, onDeadlines }: {
  requester: PortalSession
  /** The number of the ticket the address opens, as written there; null for the list alone. */
  ticket: string | null
  /** The address opens the form of a new ticket. */
  newTicket: boolean
  /** The core no longer knows the session. */
  onSignedOut: () => void
  /** The requester signed out. */
  onLeft: () => void
  onDeadlines: (deadlines: Deadlines) => void
}) {
  const { t } = useI18n()
  const name = requester.name ?? requester.address
  // Kept, as what is written on the tickets and not sent, while the requester opens a new ticket
  // and comes back to the list.
  const [filter, setFilter] = useState<ListFilter>('notClosed')
  const [writings] = useState(createWritings)
  // Whether the list is a key requester's, as it last said: kept so that its heading stays, and
  // so that a ticket and the form of a new one speak of the list as it does.
  const [ofCustomer, setOfCustomer] = useState<OfCustomer>(undefined)
  const { leave, refused: signOutRefused } = useSignOut(portalSignOut, onLeft)
  // The form opened before the list, from a link or on a reload, asks the list once. A list that
  // cannot be read is not named as a key requester's; the form's own reads say what went wrong.
  useEffect(() => {
    if (!newTicket || ofCustomer !== undefined) return
    let gone = false
    listPortalTickets(notClosed).then(
      (list) => { if (!gone) setOfCustomer(list.customer ?? null) },
      () => { if (!gone) setOfCustomer(null) })
    return () => { gone = true }
  }, [newTicket, ofCustomer])

  return (
    <div className="portal">
      {/* The fill, the line and the wordmark of the agents' bar; what it holds is the portal's own. */}
      <header className="bar portal-bar">
        <p className="wordmark">{t('portal.title')}</p>
        <div className="preferences">
          {/* Kept on the requester too; if the core misses it, the portal still speaks it here. */}
          <LanguageSwitcher onChoose={(chosen) => void choosePortalLanguage(chosen).catch(() => {})} />
          <ThemeSwitcher />
        </div>
        <p className="who">{t('portal.signedInAs', { name, customer: requester.customer })}</p>
        <button type="button" className="quiet" onClick={leave}>{t('portal.signOut')}</button>
      </header>
      <main>
        {/* In sight wherever the page is scrolled to, as on a ticket under the list. */}
        <div className="portal-notices">
          <SessionWarnings getTimeLeft={getPortalTimeLeft} onDeadlines={onDeadlines} onSignedOut={onSignedOut} />
          {signOutRefused && <p className="error" role="alert">{t('error.notFromOwnPages')}</p>}
        </div>
        <div className={newTicket ? 'portal-page' : 'portal-page wide'}>
          {newTicket ? <NewPortalTicket address={requester.address} ofCustomer={ofCustomer} onSignedOut={onSignedOut} />
            : (
              <Tickets name={name} ticket={ticket} filter={filter} onFilter={setFilter} ofCustomer={ofCustomer}
                onOfCustomer={setOfCustomer} writings={writings} onSignedOut={onSignedOut} />
            )}
        </div>
      </main>
    </div>
  )
}
