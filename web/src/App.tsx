import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type FormEvent } from 'react'
import { Account } from './Account'
import { Admin } from './Admin'
import {
  countAssetProblems,
  currentAgent,
  getTimeLeft,
  identityProviderSignIn,
  listInbox,
  listTickets,
  Refused,
  signIn,
  signInOptions,
  signOut,
  Unauthorized,
  type Agent,
  type InboxMessage,
  type OwnRefresh,
  type TicketSummary,
} from './api/client'
import { AssetList } from './AssetList'
import { AssetPage } from './AssetPage'
import { CustomerPage, Customers } from './Customers'
import { useI18n } from './i18n/context'
import { LanguageSwitcher } from './i18n/LanguageSwitcher'
import { Import } from './Import'
import { Inbox } from './Inbox'
import { PageHeadSlot } from './pageHeadSlot'
import {
  accountHref,
  adminHref,
  assetsHref,
  customersHref,
  defaultFilters,
  inboxHref,
  servicesHref,
  ticketQuery,
  ticketsHref,
  useRoute,
  type TicketFilters,
} from './route'
import { ServicePage, Services } from './Services'
import { allowedAdminTabs, roleLabel, SessionContext, type Session } from './session'
import { endReason, type Deadlines, type EndReason } from './sessionEnd'
import { SessionWarnings } from './SessionWarnings'
import { ThemeSwitcher } from './ThemeSwitcher'
import { Tickets } from './Tickets'
import { RequesterPage } from './Requester'
import { TicketView } from './TicketView'
import { useLoad } from './useAction'
import { usePoll } from './usePoll'

function App() {
  // undefined: still asking the core; null: nobody signed in.
  const { t } = useI18n()
  const [agent, setAgent] = useState<Agent | null | undefined>(undefined)
  const [unreachable, setUnreachable] = useState(false)
  // When the session ends by each limit, as the core last said, and why the last one ended.
  const deadlines = useRef<Deadlines | null>(null)
  const [ended, setEnded] = useState<EndReason | null>(null)

  useEffect(() => {
    currentAgent().then((signedIn) => {
      if (signedIn) returnToWhereSignInStarted()
      setAgent(signedIn)
    }, () => setUnreachable(true))
  }, [])

  // The core refused the session: it ended on its own, or was ended, as when the agent was
  // deactivated; the deadlines say which. Several screens may find out at once: the first one tells.
  const signedOut = useCallback(() => {
    if (deadlines.current) setEnded(endReason(deadlines.current, Date.now()))
    deadlines.current = null
    setAgent(null)
  }, [])
  const left = useCallback(() => {
    setEnded(null)
    deadlines.current = null
    setAgent(null)
  }, [])
  const signedIn = useCallback((again: Agent) => {
    setEnded(null)
    setAgent(again)
  }, [])
  const noteDeadlines = useCallback((fresh: Deadlines) => { deadlines.current = fresh }, [])

  // In the sign-in page's panel, as every page before signing in.
  if (unreachable) {
    return (
      <main className="center">
        <div className="sign-in">
          <h1>{t('app.title')}</h1>
          <p className="error">{t('error.unreachable')}</p>
          <div className="preferences">
            <LanguageSwitcher />
            <ThemeSwitcher />
          </div>
        </div>
      </main>
    )
  }
  if (agent === undefined) return null
  if (agent === null) return <SignIn ended={ended} onSignedIn={signedIn} />
  return <Desk agent={agent} onAgent={setAgent} onSignedOut={signedOut} onLeft={left} onDeadlines={noteDeadlines} />
}

/**
 * Where the agent was when they went to the identity provider to sign in, kept for this tab only:
 * the provider sends them back to the help desk's first page, and the page they were on is put back.
 */
const signInStartedAt = 'hd.signInStartedAt'

function rememberWhereSignInStarted() {
  try {
    sessionStorage.setItem(signInStartedAt, window.location.hash)
  } catch {
    // Storage refused, as in some private windows: the agent lands on the first page.
  }
}

function returnToWhereSignInStarted() {
  try {
    const hash = sessionStorage.getItem(signInStartedAt)
    sessionStorage.removeItem(signInStartedAt)
    if (hash && !window.location.hash) {
      window.history.replaceState(null, '', window.location.pathname + window.location.search + hash)
    }
  } catch {
    // As above.
  }
}

/** The same agent with the same role, as far as the screen shows it. */
const sameAgent = (a: Agent, b: Agent) => JSON.stringify(a) === JSON.stringify(b)

/** Why a sign-in through the identity provider did not open a session, as the core says it. */
const providerErrors = {
  not_in_authorized_group: 'signIn.refused.notInAuthorizedGroup',
  no_email: 'signIn.refused.noEmail',
  email_of_another_agent: 'signIn.refused.emailOfAnotherAgent',
  email_not_verified: 'signIn.refused.emailNotVerified',
  not_an_agent: 'signIn.refused.notAnAgent',
  deactivated: 'signIn.refused.deactivated',
  failed: 'signIn.refused.failed',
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

type SignInOptions = Awaited<ReturnType<typeof signInOptions>>

/** Why the session ended, as the sign-in page says it. */
const endedMessages = {
  inactivity: 'signIn.ended.inactivity',
  maximum: 'signIn.ended.maximum',
} as const

function SignIn({ ended, onSignedIn }: { ended: EndReason | null; onSignedIn: (agent: Agent) => void }) {
  const { t } = useI18n()
  const [email, setEmail] = useState('')
  const [password, setPassword] = useState('')
  const [failed, setFailed] = useState<'wrong' | 'tooManyFailures' | 'localSignInOff' | 'unreachable' | null>(null)
  const [busy, setBusy] = useState(false)
  // Read while the address still has it: React may call this twice, which reads the same.
  const [providerError] = useState(providerErrorInAddress)
  // undefined: still asking the core; null: no answer, and the page offers the password only.
  const [options, setOptions] = useState<SignInOptions | null | undefined>(undefined)
  const provider = options?.identity_provider?.label ?? null
  const localSignIn = options === null || options?.local_sign_in === true

  const askOptions = useCallback(() => {
    signInOptions().then(setOptions, () => setOptions(null))
  }, [])

  useEffect(() => {
    dropProviderErrorFromAddress()
    askOptions()
  }, [askOptions])

  async function submit(event: FormEvent) {
    event.preventDefault()
    setBusy(true)
    setFailed(null)
    try {
      const outcome = await signIn(email, password)
      if (outcome === 'signedIn') {
        const agent = await currentAgent()
        if (agent) onSignedIn(agent)
      } else {
        setFailed(outcome)
        // Switched off since the page asked: it now offers what is left.
        if (outcome === 'localSignInOff') askOptions()
      }
    } catch {
      setFailed('unreachable')
    } finally {
      setBusy(false)
    }
  }

  return (
    <main className="center">
      <form className="sign-in" onSubmit={submit}>
        <h1>{t('app.title')}</h1>
        {ended && !providerError && <p className="notice" role="status">{t(endedMessages[ended])}</p>}
        {providerError && <p className="error" role="alert">{t(providerErrors[providerError])}</p>}
        {provider !== null && (
          <>
            <a className="button provider" href={identityProviderSignIn} onClick={rememberWhereSignInStarted}>
              {t('signIn.with', { provider })}
            </a>
            {localSignIn && <p className="hint">{t('signIn.orPassword')}</p>}
          </>
        )}
        {options !== undefined && !localSignIn && provider === null && (
          <p className="error" role="alert">{t('signIn.noWayIn')}</p>
        )}
        {localSignIn && (
          <>
            <label>
              {t('signIn.email')}
              <input type="email" autoComplete="username" required value={email}
                onChange={(e) => setEmail(e.target.value)} />
            </label>
            <label>
              {t('signIn.password')}
              <input type="password" autoComplete="current-password" required value={password}
                onChange={(e) => setPassword(e.target.value)} />
            </label>
          </>
        )}
        {failed && (
          <p className="error" role="alert">
            {failed === 'wrong' ? t('signIn.wrong')
              : failed === 'tooManyFailures' ? t('signIn.tooManyFailures')
                : failed === 'localSignInOff' ? t('signIn.localSignInOff')
                  : t('error.unreachable')}
          </p>
        )}
        {localSignIn && <button type="submit" disabled={busy}>{t('signIn.submit')}</button>}
        <div className="preferences">
          <LanguageSwitcher />
          <ThemeSwitcher />
        </div>
      </form>
    </main>
  )
}

function Desk({ agent, onAgent, onSignedOut, onLeft, onDeadlines }: {
  agent: Agent
  /** The core answered with the agent again: their role may have changed meanwhile. */
  onAgent: (agent: Agent) => void
  /** The core no longer knows the session. */
  onSignedOut: () => void
  /** The agent signed out, of the help desk only. */
  onLeft: () => void
  onDeadlines: (deadlines: Deadlines) => void
}) {
  const { t, formatNumber } = useI18n()
  const route = useRoute()
  // A change to the agent's role applies from their next request, so the screen asks again with
  // every refresh, and at once after a change made here.
  const refreshAgent = useCallback(async (ownRefresh: OwnRefresh = false) => {
    const now = await currentAgent(ownRefresh)
    if (now === null) onSignedOut()
    else if (!sameAgent(now, agent)) onAgent(now)
  }, [agent, onAgent, onSignedOut])
  const session = useMemo<Session>(() => ({
    agent,
    can: (permission) => agent.permissions.includes(permission),
    allCustomers: agent.customer_access.kind === 'all',
    refresh: () => refreshAgent(),
  }), [agent, refreshAgent])
  // The filters of the list last shown, kept while a ticket or another screen is open, so that the
  // way back finds the list as it was.
  const [filters, setFilters] = useState<TicketFilters>(
    route.view === 'tickets' ? route.filters : defaultFilters)
  if (route.view === 'tickets' && ticketsHref(route.filters) !== ticketsHref(filters)) {
    setFilters(route.filters)
  }
  const listHref = ticketsHref(filters)
  const [tickets, setTickets] = useState<TicketSummary[] | null>(null)
  const [ticketsError, setTicketsError] = useState<unknown>(null)
  const [inbox, setInbox] = useState<InboxMessage[] | null>(null)
  const [inboxFailed, setInboxFailed] = useState(false)
  // Only the latest list may be shown: an answer for filters changed since must not overwrite it.
  const latest = useRef(0)

  // On a timer it is one of the UI's own refreshes, no activity of the agent's; after a change, or
  // with other filters, it is.
  const refresh = useCallback(async (ownRefresh: OwnRefresh = false) => {
    const mine = ++latest.current
    void refreshAgent(ownRefresh).catch(() => {})
    const [list, waiting] = await Promise.allSettled([
      listTickets(ticketQuery(filters), ownRefresh),
      listInbox(ownRefresh),
    ])
    if ([list, waiting].some((r) => r.status === 'rejected' && r.reason instanceof Unauthorized)) {
      onSignedOut()
      return
    }
    if (mine === latest.current) {
      if (list.status === 'fulfilled') {
        setTickets(list.value)
        setTicketsError(null)
      } else {
        // A refused filter shows the core's words instead of a list it did not give.
        if (list.reason instanceof Refused) setTickets(null)
        setTicketsError(list.reason)
      }
    }
    if (waiting.status === 'fulfilled') {
      setInbox(waiting.value)
      setInboxFailed(false)
    } else {
      setInboxFailed(true)
    }
  }, [filters, onSignedOut, refreshAgent])

  // The first load, when the desk opens, and the load with other filters are the agent's doing, and
  // count as their activity. Nothing else loads here: `refresh` also changes when a poll finds the
  // agent's role changed, which the agent did not cause, and asks nothing then.
  const latestRefresh = useRef(refresh)
  useLayoutEffect(() => {
    latestRefresh.current = refresh
  })
  useEffect(() => {
    const first = setTimeout(() => void latestRefresh.current(), 0)
    return () => clearTimeout(first)
  }, [filters])
  // Mail is read every few seconds, so the lists follow it.
  usePoll(refresh)

  async function leave() {
    // The session may be gone already: the sign-in page follows all the same.
    const atProvider = await signOut().catch(() => null)
    // The provider ends its session too, then sends the browser back to the sign-in page.
    if (atProvider) window.location.assign(atProvider)
    else onLeft()
  }
  const changed = useCallback(() => void refresh(), [refresh])
  // Held in state, not a ref: pages draw their head once the shell's element is on the page.
  const [headSlot, setHeadSlot] = useState<HTMLElement | null>(null)

  const section = route.view === 'ticket' ? 'tickets'
    : route.view === 'customer' || route.view === 'requester' || route.view === 'import' ? 'customers'
    : route.view === 'asset' ? 'assets'
    : route.view === 'service' ? 'services'
    : route.view
  const current = (s: typeof section) => (section === s ? 'page' : undefined)

  return (
    <SessionContext value={session}>
      <PageHeadSlot value={headSlot}>
        <div className="desk">
          {/* The sidebar; under 900 px a bar at the top (index.css). */}
          <header className="sidebar">
            <p className="wordmark">{t('app.title')}</p>
            <nav className="sections" aria-label={t('desk.sections')}>
              {/* The count is of the list as filtered, as the list itself shows it. */}
              <a href={listHref} aria-current={current('tickets')}>
                {t('desk.tickets')} {tickets && <span className="section-count">{formatNumber(tickets.length)}</span>}
              </a>
              <a href={inboxHref} aria-current={current('inbox')}>
                {t('desk.inbox')} {inbox && <span className="section-count">{formatNumber(inbox.length)}</span>}
              </a>
              <AssetsSection current={current('assets')} onSignedOut={onSignedOut} />
              <a href={customersHref} aria-current={current('customers')}>{t('desk.customers')}</a>
              <a href={servicesHref} aria-current={current('services')}>{t('desk.services')}</a>
              {allowedAdminTabs(session).length > 0 && (
                <a href={adminHref()} aria-current={current('admin')}>{t('desk.admin')}</a>
              )}
            </nav>
            <div className="agent">
              <p className="who">
                <span className="name">{agent.name}</span>
                <span className="role">{roleLabel(t, { administrator: agent.administrator, name: agent.role_name })}</span>
              </p>
              <div className="preferences">
                <LanguageSwitcher />
                <ThemeSwitcher />
              </div>
              <div className="leave">
                <a href={accountHref} aria-current={current('account')}>{t('desk.account')}</a>
                <button type="button" className="link" onClick={leave}>{t('desk.signOut')}</button>
              </div>
            </div>
          </header>
          <main>
            {/* What the page declares with <PageHead> is drawn here. */}
            <div className="page-head" ref={setHeadSlot} />
            <div className="page-body">
              <SessionWarnings getTimeLeft={getTimeLeft} onDeadlines={onDeadlines} onSignedOut={onSignedOut} />
              {inboxFailed && <p className="error" role="alert">{t('error.loadFailed')}</p>}
              {route.view === 'ticket' ? (
                <TicketView key={route.number} number={route.number} backHref={listHref} onChanged={changed}
                  onSignedOut={onSignedOut} />
              ) : route.view === 'inbox' ? (
                <Inbox messages={inbox} onChanged={changed} onSignedOut={onSignedOut} />
              ) : route.view === 'customers' ? (
                <Customers onSignedOut={onSignedOut} />
              ) : route.view === 'import' ? (
                <Import onSignedOut={onSignedOut} />
              ) : route.view === 'customer' ? (
                <CustomerPage key={route.id} id={route.id} onChanged={changed} onSignedOut={onSignedOut} />
              ) : route.view === 'requester' ? (
                <RequesterPage key={route.id} id={route.id} onChanged={changed} onSignedOut={onSignedOut} />
              ) : route.view === 'assets' ? (
                <AssetList filters={route.filters} onSignedOut={onSignedOut} />
              ) : route.view === 'asset' ? (
                <AssetPage key={route.id} id={route.id} onSignedOut={onSignedOut} />
              ) : route.view === 'services' ? (
                <Services onSignedOut={onSignedOut} />
              ) : route.view === 'service' ? (
                <ServicePage key={route.id} id={route.id} onSignedOut={onSignedOut} />
              ) : route.view === 'admin' ? (
                <Admin tab={route.tab} onSignedOut={onSignedOut} />
              ) : route.view === 'account' ? (
                <Account onSignedOut={onSignedOut} />
              ) : (
                <Tickets filters={route.filters} tickets={tickets} error={ticketsError} onSignedOut={onSignedOut} />
              )}
            </div>
          </main>
        </div>
      </PageHeadSlot>
    </SessionContext>
  )
}

/**
 * Asset states change over minutes, and the count may wait up to 5 seconds on a slow add-on, so it
 * is read every minute, on its own, rather than with the tickets and the inbox.
 */
const problemsRefreshMs = 60_000

/**
 * The Assets section, with the number of assets with a problem beside it, in the danger colour and
 * in words; none at zero, nor while it is not known. Only problems are counted: a laptop that is
 * merely offline is a warning, and would keep the number from ever reaching zero.
 */
function AssetsSection({ current, onSignedOut }: { current: 'page' | undefined; onSignedOut: () => void }) {
  const { t } = useI18n()
  const problems = useLoad(countAssetProblems, onSignedOut)
  usePoll(problems.reload, problemsRefreshMs)
  return (
    <a href={assetsHref()} aria-current={current}>
      {t('desk.assets')}{' '}
      {Boolean(problems.data) && <span className="section-count problems">{t('desk.problems', { count: problems.data ?? 0 })}</span>}
    </a>
  )
}

export default App
