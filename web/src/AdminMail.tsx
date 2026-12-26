// The inbox time limit, for who manages SLAs to set; and how reading and sending mail goes, what
// waits in the outbox, how agents sign in and how requesters sign in to the portal: a card each,
// with every state as a mark with its word. These are only shown: their settings live in the
// server's configuration and the command line, not here.
import { useCallback, type ReactNode } from 'react'
import {
  getIdentityProviderState,
  getMailState,
  type Activity,
  type IdentityProviderState,
  type MailState,
  type OutboxState,
  type OwnRefresh,
} from './api/client'
import { Card } from './Card'
import { useI18n } from './i18n/context'
import { InboxTimeLimitCard } from './InboxTimeLimit'
import { activityState, emailLinkState, localSignInState, outboxState } from './mailStates'
import { Problem } from './Problem'
import { ticketHref } from './route'
import { useSession } from './session'
import { WorkingStateMark } from './StateMark'
import { useLoad } from './useAction'
import { usePoll } from './usePoll'

const loadMail = (ownRefresh: OwnRefresh) => getMailState(ownRefresh)
const loadIdentityProvider = (ownRefresh: OwnRefresh) => getIdentityProviderState(ownRefresh)

export function AdminMail({ onChanged, onSignedOut }: { onChanged: () => void; onSignedOut: () => void }) {
  const { can } = useSession()
  return (
    <>
      <InboxTimeLimitCard onChanged={onChanged} onSignedOut={onSignedOut} />
      {can('mail.view') && <MailAndSignIn onSignedOut={onSignedOut} />}
    </>
  )
}

function MailAndSignIn({ onSignedOut }: { onSignedOut: () => void }) {
  const { t } = useI18n()
  const mail = useLoad(loadMail, onSignedOut)
  const provider = useLoad(loadIdentityProvider, onSignedOut)
  const { reload: reloadMail } = mail
  const { reload: reloadProvider } = provider

  const reload = useCallback(async (ownRefresh: OwnRefresh = false) => {
    await Promise.all([reloadMail(ownRefresh), reloadProvider(ownRefresh)])
  }, [reloadMail, reloadProvider])

  // Mail is read and sent every few seconds; the screen follows while it is open.
  usePoll(reload)

  const m = mail.data
  const p = provider.data
  const loading = (!m && mail.error === null) || (!p && provider.error === null)
  return (
    <>
      <div className="title-row">
        <p className="hint">{t('mail.hint')}</p>
        <button type="button" className="link" onClick={() => void reload()}>{t('admin.refresh')}</button>
      </div>
      <Problem error={mail.error} />
      <Problem error={provider.error} />
      {/* Always in the page, so that screen readers hear its words when they come. */}
      <p className="muted loading-line" role="status">{loading ? t('mail.loading') : ''}</p>
      <div className="mail-cards">
        {m && (
          <>
            <Card title={t('mail.reading')} line={<ActivityMark activity={m.reading ?? null} />}>
              {m.reading ? <ActivityFacts activity={m.reading} /> : <p className="hint">{t('mail.readingOff')}</p>}
            </Card>
            <Card title={t('mail.sending')} line={<ActivityMark activity={m.sending ?? null} />}>
              {!m.sending && <p className="hint">{t('mail.sendingOff')}</p>}
              <ActivityFacts activity={m.sending ?? null}>
                <div>
                  <dt>{t('mail.from')}</dt>
                  <dd>{m.from_address ?? <span className="muted">{t('mail.noFrom')}</span>}</dd>
                </div>
              </ActivityFacts>
            </Card>
            <Outbox outbox={m.outbox} />
          </>
        )}
        {p && (
          <>
            <AgentSignIn state={p} />
            {/* Once it is known how mail goes, or that it cannot be: the e-mail link depends on it. */}
            {(m || mail.error !== null) && <PortalSignIn state={p.portal} mail={m} />}
          </>
        )}
      </div>
    </>
  )
}

/** How reading, sending or signing in through the identity provider goes; null: not configured. */
function ActivityMark({ activity }: { activity: Activity | null }) {
  const { t } = useI18n()
  const state = activityState(activity)
  const shape = { working: 'on', failing: 'failing', idle: 'idle', notConfigured: 'off' } as const
  return <WorkingStateMark state={shape[state]}>{t(`mailState.${state}`)}</WorkingStateMark>
}

/** The server, the last success and the last error; the caller's own facts come before the error. */
function ActivityFacts({ activity: a, serverLabel, successLabel, children }: {
  /** null, when it is not configured, leaves only the caller's facts. */
  activity: Activity | null
  /** What `server` is called; the mail server by default. */
  serverLabel?: string
  /** What the last success is called; by default, as for mail. */
  successLabel?: string
  children?: ReactNode
}) {
  const { t, formatTime } = useI18n()
  return (
    <dl className="label-values">
      {a && (
        <>
          <div><dt>{serverLabel ?? t('mail.server')}</dt><dd>{a.server}</dd></div>
          <div>
            <dt>{successLabel ?? t('mail.lastSuccess')}</dt>
            <dd>{a.last_success_at ? formatTime(a.last_success_at) : t('mail.never')}</dd>
          </div>
        </>
      )}
      {children}
      {a?.last_error && (
        <div>
          <dt>{t('mail.lastError')}</dt>
          <dd>
            {a.last_error_at && <div>{formatTime(a.last_error_at)}</div>}
            {/* One that a success has followed is past, and no longer in the colour of what is wrong. */}
            <div className={activityState(a) === 'failing' ? 'error' : undefined}>{a.last_error}</div>
          </dd>
        </div>
      )}
    </dl>
  )
}

/** How many replies wait, since when, and those that failed, with why and when they are tried again. */
function Outbox({ outbox }: { outbox: OutboxState }) {
  const { t, formatTime, formatNumber } = useI18n()
  const state = outboxState(outbox)
  const shape = { gaveUp: 'failing', retrying: 'warning', waiting: 'idle', empty: 'on' } as const
  return (
    <Card className="outbox" title={t('mail.outbox')}
      line={<WorkingStateMark state={shape[state]}>{t(`outboxState.${state}`)}</WorkingStateMark>}>
      <p>
        {/* Those given up on are counted too, and no longer wait. */}
        {outbox.waiting === 0
          ? t('mail.nothingWaiting')
          : outbox.oldest_waiting_at
            ? t(state === 'gaveUp' ? 'mail.notSentSince' : 'mail.waitingSince',
              { count: outbox.waiting, date: formatTime(outbox.oldest_waiting_at) })
            : t(state === 'gaveUp' ? 'mail.notSent' : 'mail.waiting', { count: outbox.waiting })}
      </p>
      {outbox.failing.length > 0 && (
        <>
          <h3>{t('mail.failing')}</h3>
          {state === 'gaveUp' && <p className="hint">{t('mail.gaveUpHint')}</p>}
          <div className="table-scroll">
            <table className="data">
              <thead>
                <tr>
                  <th>{t('mail.ticket')}</th><th>{t('mail.subject')}</th><th>{t('mail.to')}</th>
                  <th className="figure">{t('mail.attempts')}</th><th>{t('mail.nextAttempt')}</th>
                </tr>
              </thead>
              <tbody>
                {outbox.failing.map((f, i) => (
                  <tr key={`${f.ticket_number ?? ''}-${i}`}>
                    <td>
                      {f.ticket_number != null
                        ? <a href={ticketHref(f.ticket_number)}>#{f.ticket_number}</a>
                        : <span className="muted">—</span>}
                    </td>
                    <td className="wrap">
                      {f.subject}
                      {f.last_error && <div className="error small">{f.last_error}</div>}
                    </td>
                    <td>{f.to_address ?? <span className="muted">—</span>}</td>
                    <td className="figure">{formatNumber(f.attempts)}</td>
                    <td>
                      {f.given_up
                        ? <WorkingStateMark state="failing">{t('mail.gaveUp')}</WorkingStateMark>
                        : f.next_attempt_at ? formatTime(f.next_attempt_at) : '—'}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </>
      )}
    </Card>
  )
}

/** A way to sign in, in its card: its name, its state and what there is to say of it. */
function SignInWay({ name, mark, children }: { name: string; mark: ReactNode; children: ReactNode }) {
  return (
    <div className="sign-in-way">
      <div className="sign-in-way-head"><h3>{name}</h3>{mark}</div>
      {children}
    </div>
  )
}

/** Whether a way to sign in that the command line switches is on. */
function SwitchMark({ on }: { on: boolean }) {
  const { t } = useI18n()
  return <WorkingStateMark state={on ? 'on' : 'off'}>{on ? t('mailState.on') : t('mailState.off')}</WorkingStateMark>
}

/** What the button that signs in through an identity provider says. */
function ButtonFact({ label }: { label: string }) {
  const { t } = useI18n()
  return <div><dt>{t('identityProvider.label')}</dt><dd>{t('identityProvider.labelValue', { label })}</dd></div>
}

function AgentSignIn({ state }: { state: IdentityProviderState }) {
  const { t } = useI18n()
  const provider = state.openid_connect
  const local = localSignInState(state)
  return (
    <Card title={t('agentSignIn.title')}>
      <SignInWay name={t('identityProvider.title')} mark={<ActivityMark activity={provider?.activity ?? null} />}>
        {provider
          ? (
            <ActivityFacts activity={provider.activity} serverLabel={t('identityProvider.issuer')}
              successLabel={t('identityProvider.lastSuccess')}>
              <ButtonFact label={provider.label} />
            </ActivityFacts>
          )
          : local === 'on' && <p className="hint">{t('identityProvider.off')}</p>}
      </SignInWay>
      <SignInWay name={t('identityProvider.localSignIn')}
        mark={local === 'lockedOut'
          ? <WorkingStateMark state="failing">{t('mailState.off')}</WorkingStateMark>
          : <SwitchMark on={local === 'on'} />}>
        {local === 'lockedOut'
          ? <p className="error small">{t('agentSignIn.lockedOut')}</p>
          : <p className="hint">{local === 'on' ? t('identityProvider.localSignInOn') : t('identityProvider.localSignInOff')}</p>}
      </SignInWay>
    </Card>
  )
}

function PortalSignIn({ state: { email_link: on, identity_provider: provider }, mail }: {
  state: IdentityProviderState['portal']
  /** null when it could not be read. */
  mail: MailState | null
}) {
  const { t } = useI18n()
  const emailLink = emailLinkState(on, mail)
  const said = {
    on: 'portalSignIn.emailLinkOn',
    off: 'portalSignIn.emailLinkOff',
    cannotSend: 'portalSignIn.emailLinkCannotSend',
    notKnown: 'portalSignIn.emailLinkNotKnown',
  } as const
  return (
    <Card title={t('portalSignIn.title')}>
      <SignInWay name={t('portalSignIn.emailLink')} mark={emailLink === 'cannotSend'
        ? <WorkingStateMark state="warning">{t('mailState.cannotSendLinks')}</WorkingStateMark>
        : emailLink === 'notKnown'
          ? <WorkingStateMark state="idle">{t('mailState.notKnown')}</WorkingStateMark>
          : <SwitchMark on={emailLink === 'on'} />}>
        <p className="hint">{t(said[emailLink])}</p>
      </SignInWay>
      {/* The core says which provider it is, not whether signing in through it works. */}
      <SignInWay name={t('portalSignIn.provider')} mark={(
        <WorkingStateMark state={provider ? 'on' : 'off'}>
          {provider ? t('mailState.configured') : t('mailState.notConfigured')}
        </WorkingStateMark>
      )}>
        {provider
          ? (
            <dl className="label-values">
              <div><dt>{t('identityProvider.issuer')}</dt><dd>{provider.issuer}</dd></div>
              <ButtonFact label={provider.label} />
            </dl>
          )
          : emailLink === 'on' && <p className="hint">{t('portalSignIn.providerOff')}</p>}
      </SignInWay>
    </Card>
  )
}
