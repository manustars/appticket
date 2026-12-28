import { useCallback, useEffect, useId, useLayoutEffect, useMemo, useRef, useState, type FormEvent } from 'react'
import { flushSync } from 'react-dom'
import { Account } from './Account'
import { Admin } from './Admin'
import {
  countInbox,
  currentAgent,
  getTimeLeft,
  identityProviderSignIn,
  listInbox,
  listTickets,
  notFromOwnPages,
  Refused,
  signIn,
  signInOptions,
  signOut,
  Unauthorized,
  type Agent,
  type OwnRefresh,
  type TicketSummary,
} from './api/client'
import { AssetList } from './AssetList'
import { AssetPage } from './AssetPage'
import { Bar } from './Bar'
import { Bench } from './Bench'
import { CustomerPage, Customers } from './Customers'
import type { FindOpen } from './Find'
import type { Action } from './findRules'
import { useI18n } from './i18n/context'
import { LanguageSwitcher } from './i18n/LanguageSwitcher'
import { Import } from './Import'
import { Inbox } from './Inbox'
import { isNarrow } from './narrow'
import { PageHeadSlot } from './pageHeadSlot'
import {
  assetHref,
  defaultFilters,
  go,
  newTicketHref,
  replace,
  ticketHref,
  ticketQuery,
  ticketsHref,
  useRoute,
  type TicketFilters,
} from './route'
import { sectionOf } from './sections'
import { ServicePage, Services } from './Services'
import { SessionContext, type Session } from './session'
import { useSessionEnd, type Deadlines, type EndReason } from './sessionEnd'
import { SessionWarnings } from './SessionWarnings'
import { Statistics } from './Statistics'
import { chooseTheme, otherTheme } from './theme'
import { ThemeSwitcher } from './ThemeSwitcher'
import { Toasts } from './Toast'
import { RequesterPage } from './Requester'
import { useLoad } from './useAction'
import { useKeyboardPlace } from './useKeyboardPlace'
import { usePoll } from './usePoll'
import { useSignOut } from './useSignOut'
import { useUndo } from './useUndo'
import { WaitingButton } from './WaitingButton'

function App() {
  // undefined: still asking the core; null: nobody signed in.
  const { t } = useI18n()
  const [agent, setAgent] = useState<Agent | null | undefined>(undefined)
  const [unreachable, setUnreachable] = useState(false)
  // The core refused the session: it ended on its own, or was ended, as when the agent was
  // deactivated; the deadlines say which.
  const { ended, signedOut, left, began, noteDeadlines } = useSessionEnd(setAgent)

  useEffect(() => {
    currentAgent().then((signedIn) => {
      if (signedIn) returnToWhereSignInStarted()
      setAgent(signedIn)
    }, () => setUnreachable(true))
  }, [])

  const signedIn = useCallback((again: Agent) => {
    began()
    setAgent(again)
  }, [began])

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
  // The toasts go with the desk: none about a ticket is left on, or comes to, the
  // sign-in page, and whoever signs in next is not offered to undo what another did.
  return (
    <Toasts>
      <Desk agent={agent} onAgent={setAgent} onSignedOut={signedOut} onLeft={left} onDeadlines={noteDeadlines} />
    </Toasts>
  )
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
  const [failed, setFailed] = useState<'wrong' | 'tooManyFailures' | 'localSignInOff' | 'notFromOwnPages' | 'unreachable' | null>(null)
  const [busy, setBusy] = useState(false)
  // Read while the address still has it: React may call this twice, which reads the same.
  const [providerError] = useState(providerErrorInAddress)
  // undefined: still asking the core; null: no answer, and the page offers the password only.
  const [options, setOptions] = useState<SignInOptions | null | undefined>(undefined)
  const provider = options?.identity_provider?.label ?? null
  const localSignIn = options === null || options?.local_sign_in === true
  const id = useId()
  const placeKeyboard = useKeyboardPlace()

  const askOptions = useCallback(() => signInOptions().then(setOptions, () => setOptions(null)), [])

  useEffect(() => {
    dropProviderErrorFromAddress()
    void askOptions()
  }, [askOptions])

  async function submit(event: FormEvent) {
    event.preventDefault()
    const from = document.activeElement
    setBusy(true)
    setFailed(null)
    try {
      const outcome = await signIn(email, password)
      if (outcome === 'signedIn') {
        const agent = await currentAgent()
        if (agent) onSignedIn(agent)
      } else {
        setFailed(outcome)
        // Switched off since the page asked: it now offers what is left, and the keyboard, which was
        // in the fields, goes on from there.
        if (outcome === 'localSignInOff') void askOptions().then(() => { if (from) placeKeyboard(from, `${id}-provider`) })
      }
    } catch (error) {
      setFailed(notFromOwnPages(error) ? 'notFromOwnPages' : 'unreachable')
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
            <a id={`${id}-provider`} className={localSignIn ? 'button provider' : 'button provider only'}
              href={identityProviderSignIn} onClick={rememberWhereSignInStarted}>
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
                  : failed === 'notFromOwnPages' ? t('error.notFromOwnPages')
                    : t('error.unreachable')}
          </p>
        )}
        {localSignIn && <WaitingButton type="submit" busy={busy}>{t('signIn.submit')}</WaitingButton>}
        <div className="preferences">
          <LanguageSwitcher />
          <ThemeSwitcher />
        </div>
      </form>
    </main>
  )
}

/** In place of the inbox's messages where they do not show. */
const noMessages = () => Promise.resolve(null)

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
  const { t } = useI18n()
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
  // The bench's filters change in place: going back leaves the bench rather than undoing each
  // filter. Beside a ticket's own address they change without leaving it, and are kept only here.
  const onList = route.view === 'tickets'
  const changeFilters = useCallback((next: TicketFilters) => {
    if (onList) replace(ticketsHref(next))
    else setFilters(next)
  }, [onList])
  // The ticket at whose address the bench is, which stays open under the panel of a new ticket.
  const [behind, setBehind] = useState<number | null>(null)
  const adding = route.view === 'newTicket'
  const onTicket = adding ? behind : route.view === 'ticket' ? route.number : null
  if (onTicket !== behind) setBehind(onTicket)
  // The asset whose page asked for the panel, until the agent goes elsewhere: back there the keyboard
  // is again on the button that asked.
  const [askedFrom, setAskedFrom] = useState<string | null>(null)
  if (askedFrom !== null && !adding && !(route.view === 'asset' && route.id === askedFrom)) setAskedFrom(null)
  // An entry of the history that comes right after the page the panel was asked from says so: closing
  // it goes back there, where the browser's Back would go. The others, a link's or the one the panel
  // is put back with when the agent chose to stay on it (holdAddress), do not.
  const askedHere = () => window.history.replaceState({ askedHere: true }, '')
  const askNewTicket = () => {
    // A customer picked in the filter is the likely one for the new ticket.
    go(newTicketHref({ customer: filters.customer }))
    // From a page that is not the bench, closing it leaves on the bench.
    if (onList || route.view === 'ticket') askedHere()
  }
  const askNewTicketOn = (asset: string) => {
    setAskedFrom(asset)
    go(newTicketHref({ asset }))
    askedHere()
  }
  const closeNewTicket = () => {
    if (window.history.state?.askedHere) window.history.back()
    else replace(askedFrom !== null ? assetHref(askedFrom) : behind !== null ? ticketHref(behind) : listHref)
  }
  const [find, setFind] = useState<FindOpen>(null)
  // Where the panel that finds things leads, and J and K where the queue is not shown: the page's
  // start says its name and takes the keyboard, as the control that had it may be gone with the page
  // before.
  const [ledTo, setLedTo] = useState('')
  const pageStart = useRef<HTMLParagraphElement>(null)
  const open = (href: string, name: string, to = go) => {
    flushSync(() => setLedTo(name))
    to(href)
    pageStart.current?.focus({ preventScroll: true })
  }
  // As the bench's switch does: the other filters stay, and so does the ticket open beside it. From
  // where the queue does not show, it leads there.
  const showQueueOf = (assignee: string) => {
    const next = { ...filters, assignee }
    if (onList || (route.view === 'ticket' && !isNarrow())) changeFilters(next)
    else open(ticketsHref(next), t('desk.tickets'))
  }
  const actions: Record<Exclude<Action, 'shortcuts'>, () => void> = {
    newTicket: askNewTicket,
    mine: () => showQueueOf('me'),
    unassigned: () => showQueueOf('none'),
    everyones: () => showQueueOf(''),
    theme: () => chooseTheme(otherTheme()),
  }
  // The tickets the bar counts: those of the bench's filters, as the list gives them, at most 200.
  // The bench reads its queue by itself, in pages (useQueue.ts).
  const [tickets, setTickets] = useState<TicketSummary[] | null>(null)
  // The bar and the bench count the inbox on every page; its messages are read only where they show.
  const inbox = useLoad(countInbox, onSignedOut)
  const messages = useLoad(route.view === 'inbox' ? listInbox : noMessages, onSignedOut)
  const { leave, refused: signOutRefused } = useSignOut(signOut, onLeft)
  // Only the latest list may be shown: an answer for filters changed since must not overwrite it.
  const latest = useRef(0)

  // On a timer it is one of the UI's own refreshes, no activity of the agent's; after a change, or
  // with other filters, it is.
  const refresh = useCallback(async (ownRefresh: OwnRefresh = false) => {
    const mine = ++latest.current
    void refreshAgent(ownRefresh).catch(() => {})
    await listTickets(ticketQuery(filters), ownRefresh).then((tickets) => {
      if (mine === latest.current) setTickets(tickets)
    }, (error: unknown) => {
      if (error instanceof Unauthorized) onSignedOut()
      // A refused filter counts nothing, and the bench shows the core's words; a list that could
      // not be had leaves the count as it was.
      else if (error instanceof Refused && mine === latest.current) setTickets(null)
    })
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
  // Each is shown when it answers: the ticket list may wait for an add-on that says nothing, and the
  // inbox must not wait with it.
  const { reload: reloadInbox } = inbox
  const { reload: reloadMessages } = messages
  const refreshAll = useCallback((ownRefresh: OwnRefresh = false) => {
    void refresh(ownRefresh)
    void reloadInbox(ownRefresh)
    void reloadMessages(ownRefresh)
  }, [refresh, reloadInbox, reloadMessages])
  // Mail is read every few seconds, so the lists follow it.
  usePoll(refreshAll)

  const changed = useCallback(() => refreshAll(), [refreshAll])
  const undo = useUndo(session, changed, onSignedOut)
  // Held in state, not a ref: pages draw their head once the shell's element is on the page.
  const [headSlot, setHeadSlot] = useState<HTMLElement | null>(null)

  return (
    <SessionContext value={session}>
      <PageHeadSlot value={headSlot}>
        <>
          <Bar section={sectionOf(route)} accountCurrent={route.view === 'account'} listHref={listHref}
            tickets={tickets?.length ?? null} inbox={inbox.data}
            find={find} onFind={setFind} onAction={(action) => actions[action]()} onOpen={open} onLeave={leave} onSignedOut={onSignedOut} />
          <main>
            {/* Not the page itself, which a press on any of its words would then focus; empty again
                once the keyboard goes on, as the page has its own heading. */}
            <p className="page-start visually-hidden" ref={pageStart} tabIndex={-1} onBlur={() => setLedTo('')}>{ledTo}</p>
            {/* What the page declares with <PageHead> is drawn here. */}
            <div className="page-head" ref={setHeadSlot} />
            <div className="page-body">
              <SessionWarnings getTimeLeft={getTimeLeft} onDeadlines={onDeadlines} onSignedOut={onSignedOut} />
              {signOutRefused && <p className="error" role="alert">{t('error.notFromOwnPages')}</p>}
              {(inbox.error !== null || messages.error !== null) && <p className="error" role="alert">{t('error.loadFailed')}</p>}
              {route.view === 'inbox' ? (
                <Inbox messages={messages.data} onChanged={changed} onSignedOut={onSignedOut} />
              ) : route.view === 'customers' ? (
                <Customers onSignedOut={onSignedOut} />
              ) : route.view === 'import' ? (
                <Import onSignedOut={onSignedOut} />
              ) : route.view === 'customer' ? (
                <CustomerPage key={route.id} id={route.id} tab={route.tab} onChanged={changed} onSignedOut={onSignedOut} />
              ) : route.view === 'requester' ? (
                <RequesterPage key={route.id} id={route.id} onChanged={changed} onSignedOut={onSignedOut} />
              ) : route.view === 'assets' ? (
                <AssetList filters={route.filters} onSignedOut={onSignedOut} />
              ) : route.view === 'asset' ? (
                <AssetPage key={route.id} id={route.id} onOpenTicket={() => askNewTicketOn(route.id)}
                  cameBack={askedFrom === route.id} onSignedOut={onSignedOut} />
              ) : route.view === 'services' ? (
                <Services onSignedOut={onSignedOut} />
              ) : route.view === 'service' ? (
                <ServicePage key={route.id} id={route.id} onSignedOut={onSignedOut} />
              ) : route.view === 'statistics' ? (
                <Statistics tab={route.tab} filters={route.filters} onSignedOut={onSignedOut} />
              ) : route.view === 'admin' ? (
                <Admin tab={route.tab} item={route.item} onChanged={changed} onSignedOut={onSignedOut} />
              ) : route.view === 'account' ? (
                <Account onSignedOut={onSignedOut} />
              ) : (
                // The list's address, a ticket's and the new ticket's are the same bench: going from one
                // to the other keeps the queue as it is read and the ticket as it is open.
                <Bench filters={filters} number={onTicket} listHref={listHref}
                  inbox={inbox.data} newTicket={adding ? route : null} onNewTicket={askNewTicket}
                  onCloseNewTicket={closeNewTicket} onFilters={changeFilters}
                  onOpen={open} onOpenNew={(href, name) => open(href, name, replace)} onShortcuts={() => setFind('shortcuts')} undoings={undo.undoings} onUndoable={undo.changed}
                  onChanged={changed} onSignedOut={onSignedOut} />
              )}
            </div>
          </main>
        </>
      </PageHeadSlot>
    </SessionContext>
  )
}

export default App
