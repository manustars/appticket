// Administration: the help desk's agents, its roles, its asset kinds, its topics, its add-ons, the
// state of its mail and the record of remote sessions. Each tab but the record needs a permission
// of its own, and every one access to all customers too; only the tabs the agent may see are shown.
import { Fragment, useId, useState, type FormEvent } from 'react'
import { AdminAddons } from './AdminAddons'
import { AdminKinds } from './AdminKinds'
import { AdminMail } from './AdminMail'
import { AdminRemoteSessions } from './AdminRemoteSessions'
import { AdminRoles } from './AdminRoles'
import { AdminTopics } from './AdminTopics'
import {
  addAgent,
  deactivateAgent,
  getDefaultCustomerAccess,
  listAgentAccounts,
  listAllCustomers,
  listRoles,
  reactivateAgent,
  removeAgentPassword,
  resetAgentPassword,
  setAgentCustomerAccess,
  setAgentRole,
  setDefaultCustomerAccess,
  unlinkAgentIdentity,
  type AgentAccount,
  type CustomerAccessChange,
  type CustomerAccessView,
  type DefaultCustomerAccess,
  type Role,
} from './api/client'
import type { Key } from './i18n/catalog'
import { useI18n } from './i18n/context'
import { PageHead } from './PageHead'
import { Problem } from './Problem'
import { adminHref, type AdminTab } from './route'
import { allowedAdminTabs, covers, roleLabel, useSession, type Session } from './session'
import { useAction, useLoad, type Action } from './useAction'

/** The name of each tab, by its id. */
const tabLabel = {
  agents: 'admin.agents',
  roles: 'admin.roles',
  kinds: 'admin.kinds',
  topics: 'admin.topics',
  addons: 'admin.addons',
  mail: 'admin.mail',
  'remote-sessions': 'admin.remoteSessions',
} as const satisfies Record<AdminTab, Key>

export function Admin({ tab, onSignedOut }: { tab: AdminTab | null; onSignedOut: () => void }) {
  const { t } = useI18n()
  const session = useSession()
  const allowed = allowedAdminTabs(session)
  // `#/admin` shows the first tab the agent may see.
  const shown = tab ?? allowed[0] ?? null
  return (
    <div className="page admin">
      <PageHead title={t('admin.title')} />
      {allowed.length > 0 && (
        <nav className="tabs" aria-label={t('admin.title')}>
          {allowed.map((tab) => (
            <a key={tab} href={adminHref(tab)} aria-current={tab === shown ? 'page' : undefined}>
              {t(tabLabel[tab])}
            </a>
          ))}
        </nav>
      )}
      {shown === null || !allowed.includes(shown) ? (
        <p className="notice">{t(session.allCustomers ? 'admin.notAllowed' : 'admin.needsAllCustomers')}</p>
      ) : shown === 'agents' ? (
        <Agents onSignedOut={onSignedOut} />
      ) : shown === 'roles' ? (
        <AdminRoles onSignedOut={onSignedOut} />
      ) : shown === 'kinds' ? (
        <AdminKinds onSignedOut={onSignedOut} />
      ) : shown === 'topics' ? (
        <AdminTopics onSignedOut={onSignedOut} />
      ) : shown === 'addons' ? (
        <AdminAddons onSignedOut={onSignedOut} />
      ) : shown === 'mail' ? (
        <AdminMail onSignedOut={onSignedOut} />
      ) : (
        <AdminRemoteSessions onSignedOut={onSignedOut} />
      )}
    </div>
  )
}

const loadAgents = () => listAgentAccounts()
const loadRoles = () => listRoles()
const loadCustomers = () => listAllCustomers()
const loadDefaultAccess = () => getDefaultCustomerAccess()

/** A password the core generated, shown once to the agent who asked for it. */
interface Secret {
  kind: 'added' | 'reset'
  name: string
  email: string
  password: string
}

/** What the last change to an agent, or to what new agents get, did beyond what the page shows. */
type Done =
  | { kind: 'deactivated' | 'customerAccessChanged'; name: string; unassigned: number }
  | { kind: 'reactivated' | 'passwordRemoved' | 'unlinked'; name: string }
  | { kind: 'defaultAccessChanged' }

/** How the agent signs in: the key of its words. */
function signsInWith(a: AgentAccount) {
  if (a.has_local_password && a.has_linked_identity) return 'agents.signIn.both' as const
  if (a.has_local_password) return 'agents.signIn.localPassword' as const
  if (a.has_linked_identity) return 'agents.signIn.identityProvider' as const
  return 'agents.signIn.none' as const
}

/** Whether the agent of `session` can give `role`: only what their own role allows, and only an Administrator the Administrator role. */
function canGive(session: Session, role: Role): boolean {
  if (role.administrator) return session.agent.administrator
  return covers(session.agent.permissions, role.permissions)
}

function Agents({ onSignedOut }: { onSignedOut: () => void }) {
  const { t, formatTime } = useI18n()
  const session = useSession()
  const agents = useLoad(loadAgents, onSignedOut)
  const roles = useLoad(loadRoles, onSignedOut)
  const action = useAction(onSignedOut)
  // Kept above the list, so that reloading it after the change does not lose the password.
  const [secret, setSecret] = useState<Secret | null>(null)
  const [done, setDone] = useState<Done | null>(null)
  // The agent whose customer access is being changed, below their row.
  const [editingAccess, setEditingAccess] = useState<string | null>(null)
  const id = useId()
  // Those who work at the help desk first, deactivated ones after them.
  const rows = agents.data
    ? [...agents.data.filter((a) => !a.deactivated_at), ...agents.data.filter((a) => a.deactivated_at)]
    : null

  /** Whether the signed-in agent may act on `a`: they hold every permission of `a`'s role. */
  function canActOn(a: AgentAccount): boolean {
    const role = roles.data?.find((r) => r.id === a.role_id)
    return role ? canGive(session, role) : false
  }

  async function changed(own: boolean) {
    await agents.reload()
    // A change to one's own role changes what this screen, and every other, may show.
    if (own) await session.refresh().catch(() => {})
  }

  function changeRole(a: AgentAccount, roleId: string) {
    const own = a.id === session.agent.id
    if (own && !window.confirm(t('agents.confirmOwnRole'))) return
    setDone(null)
    void action.run(() => setAgentRole(a.id, roleId)).then(() => changed(own))
  }

  function reset(a: AgentAccount) {
    if (!window.confirm(t('agents.confirmReset', { name: a.name }))) return
    setDone(null)
    let password = ''
    void action.run(async () => {
      password = await resetAgentPassword(a.id)
    }).then(async (ok) => {
      if (ok) setSecret({ kind: 'reset', name: a.name, email: a.email, password })
      // An agent without a local password has one now.
      await changed(false)
    })
  }

  function deactivate(a: AgentAccount) {
    if (!window.confirm(t('agents.confirmDeactivate', { name: a.name }))) return
    let unassigned = 0
    void action.run(async () => {
      unassigned = await deactivateAgent(a.id)
    }).then(async (ok) => {
      if (ok) setDone({ kind: 'deactivated', name: a.name, unassigned })
      await changed(false)
    })
  }

  function reactivate(a: AgentAccount) {
    void action.run(() => reactivateAgent(a.id)).then(async (ok) => {
      if (ok) setDone({ kind: 'reactivated', name: a.name })
      await changed(false)
    })
  }

  function removePassword(a: AgentAccount) {
    if (!window.confirm(t('agents.confirmRemovePassword', { name: a.name }))) return
    setDone(null)
    void action.run(() => removeAgentPassword(a.id)).then(async (ok) => {
      if (ok) setDone({ kind: 'passwordRemoved', name: a.name })
      await changed(false)
    })
  }

  function unlink(a: AgentAccount) {
    if (!window.confirm(t('agents.confirmUnlink', { name: a.name }))) return
    setDone(null)
    void action.run(() => unlinkAgentIdentity(a.id)).then(async (ok) => {
      if (ok) setDone({ kind: 'unlinked', name: a.name })
      await changed(false)
    })
  }

  return (
    <>
      {secret && <SecretNotice secret={secret} onDismiss={() => setSecret(null)} />}
      {/* What new agents get is confirmed in its own panel. */}
      {done && done.kind !== 'defaultAccessChanged' && (
        <p className="done" role="status">
          {done.kind === 'deactivated' || done.kind === 'customerAccessChanged'
            ? t(`agents.${done.kind}`, { name: done.name, count: done.unassigned })
            : t(`agents.${done.kind}`, { name: done.name })}
        </p>
      )}
      <section className="panel" aria-labelledby={`${id}-title`}>
        <h2 id={`${id}-title`}>{t('agents.title')}</h2>
        <Problem error={agents.error ?? roles.error} />
        {rows && rows.length > 0 && (
          <table className="data agents">
            <thead>
              <tr>
                <th>{t('agents.name')}</th><th>{t('agents.role')}</th>
                <th>{t('agents.customerAccess')}</th>
                <th>{t('agents.signsInWith')}</th><th>{t('agents.lastSignIn')}</th>
                <th><span className="visually-hidden">{t('table.actions')}</span></th>
              </tr>
            </thead>
            <tbody>
              {rows.map((a) => {
                const own = a.id === session.agent.id
                const may = canActOn(a)
                const givable = roles.data?.filter((r) => r.id === a.role_id || canGive(session, r)) ?? []
                // An Administrator always has access to all customers, and nobody changes their own. A
                // deactivated agent's is hidden as their role is: the core accepts both, but neither
                // matters until they are reactivated.
                const mayChangeAccess = may && !own && !a.administrator && !a.deactivated_at
                return (
                  <Fragment key={a.id}>
                  <tr className={a.deactivated_at ? 'retired' : ''}>
                    <td>
                      {a.name}
                      {own && <> <span className="marker">{t('agents.you')}</span></>}
                      {a.deactivated_at && (
                        <> <span className="marker retired">{t('agents.deactivatedOn', { date: formatTime(a.deactivated_at) })}</span></>
                      )}
                      {/* The address under the name, broken only before its @ when it must be. */}
                      <span className="address">{a.email.replace(/@.*/, '')}<wbr />{a.email.replace(/^[^@]*/, '')}</span>
                    </td>
                    <td>
                      {may && !a.deactivated_at && roles.data ? (
                        <select aria-label={t('agents.roleOf', { name: a.name })} value={a.role_id}
                          disabled={action.busy} onChange={(e) => changeRole(a, e.target.value)}>
                          {givable.map((r) => <option key={r.id} value={r.id}>{roleLabel(t, r)}</option>)}
                        </select>
                      ) : (
                        roleLabel(t, { administrator: a.administrator, name: a.role_name })
                      )}
                    </td>
                    <td>
                      <CustomerAccessSummary access={a.customer_access} />
                      {mayChangeAccess && editingAccess !== a.id && (
                        <>
                          {' '}
                          <button type="button" className="link" disabled={action.busy}
                            onClick={() => { setDone(null); setEditingAccess(a.id) }}>
                            {t('agents.changeCustomerAccess')}
                          </button>
                        </>
                      )}
                    </td>
                    <td>{t(signsInWith(a))}</td>
                    <td className="when">
                      {a.last_signed_in_at ? formatTime(a.last_signed_in_at) : <span className="muted">{t('agents.neverSignedIn')}</span>}
                    </td>
                    <td className="row-actions">
                      {/* One's own password is changed from one's account; one does not deactivate oneself. */}
                      {may && !own && !a.deactivated_at && (
                        <>
                          <button type="button" className="link" disabled={action.busy} onClick={() => reset(a)}>
                            {t('agents.resetPassword')}
                          </button>
                          {/* Either way in is taken away only from an agent who keeps the other. */}
                          {a.has_local_password && a.has_linked_identity && (
                            <>
                              <button type="button" className="link" disabled={action.busy} onClick={() => removePassword(a)}>
                                {t('agents.removePassword')}
                              </button>
                              <button type="button" className="link" disabled={action.busy} onClick={() => unlink(a)}>
                                {t('agents.unlinkIdentity')}
                              </button>
                            </>
                          )}
                          <button type="button" className="link danger" disabled={action.busy} onClick={() => deactivate(a)}>
                            {t('agents.deactivate')}
                          </button>
                        </>
                      )}
                      {may && a.deactivated_at && (
                        <button type="button" className="link" disabled={action.busy} onClick={() => reactivate(a)}>
                          {t('agents.reactivate')}
                        </button>
                      )}
                    </td>
                  </tr>
                  {mayChangeAccess && editingAccess === a.id && (
                    <tr>
                      <td colSpan={6}>
                        <CustomerAccessEditor agent={a} action={action} onSignedOut={onSignedOut}
                          onCancel={() => setEditingAccess(null)}
                          onSaved={async (unassigned) => {
                            setEditingAccess(null)
                            setDone({ kind: 'customerAccessChanged', name: a.name, unassigned })
                            await changed(false)
                          }} />
                      </td>
                    </tr>
                  )}
                  </Fragment>
                )
              })}
            </tbody>
          </table>
        )}
        <p className="hint">{t('agents.handOutHint')}</p>
        <p className="hint">{t('agents.customerAccessHint')}</p>
        <p className="hint">{t('agents.signInHint')}</p>
        <Problem error={action.error} />
      </section>
      <AddAgent roles={roles.data} session={session} action={action}
        onAdded={async (added) => {
          setDone(null)
          setSecret(added)
          await agents.reload()
        }} />
      <DefaultAccess saved={done?.kind === 'defaultAccessChanged'} onSignedOut={onSignedOut}
        onSaved={() => setDone({ kind: 'defaultAccessChanged' })} />
    </>
  )
}

function AddAgent({ roles, session, action, onAdded }: {
  roles: Role[] | null
  session: Session
  /** Shared with the list, so that one change runs at a time. */
  action: Action
  onAdded: (secret: Secret) => Promise<void>
}) {
  const { t } = useI18n()
  const [email, setEmail] = useState('')
  const [name, setName] = useState('')
  // null until the agent picks: the default role, once the roles have arrived.
  const [chosen, setChosen] = useState<string | null>(null)
  const id = useId()
  const givable = roles?.filter((r) => canGive(session, r)) ?? []
  const roleId = chosen ?? givable.find((r) => r.default)?.id ?? ''

  function submit(event: FormEvent) {
    event.preventDefault()
    if (!email.trim() || !name.trim() || !roleId) return
    let password = ''
    const added = { email: email.trim(), name: name.trim() }
    void action.run(async () => {
      password = (await addAgent(added.email, added.name, roleId)).password
    }).then(async (ok) => {
      if (!ok) return
      setEmail('')
      setName('')
      setChosen(null)
      await onAdded({ kind: 'added', ...added, password })
    })
  }

  return (
    <section className="panel" aria-labelledby={`${id}-title`}>
      <h2 id={`${id}-title`}>{t('agents.add')}</h2>
      <form className="inline-form" onSubmit={submit}>
        <label>
          {t('agents.email')}
          <input type="email" required value={email} placeholder={t('agents.emailPlaceholder')}
            onChange={(e) => setEmail(e.target.value)} />
        </label>
        <label>
          {t('agents.name')}
          <input required value={name} onChange={(e) => setName(e.target.value)} />
        </label>
        <label>
          {t('agents.role')}
          <select required value={roleId} disabled={!roles} onChange={(e) => setChosen(e.target.value)}>
            {!roles && <option value="">{t('agents.loadingRoles')}</option>}
            {roles && !roleId && <option value="">{t('agents.chooseRole')}</option>}
            {givable.map((r) => (
              <option key={r.id} value={r.id}>
                {r.default ? t('agents.defaultRole', { name: roleLabel(t, r) }) : roleLabel(t, r)}
              </option>
            ))}
          </select>
        </label>
        <button type="submit" disabled={action.busy || !email.trim() || !name.trim() || !roleId}>
          {t('agents.addSubmit')}
        </button>
      </form>
      <p className="hint">{t('agents.addHint')}</p>
    </section>
  )
}

/** The customer access new agents get, set beside the default role: all customers or none. */
function DefaultAccess({ saved, onSignedOut, onSaved }: {
  /** Whether the last change on the page was saving it, which this panel confirms. */
  saved: boolean
  onSignedOut: () => void
  onSaved: () => void
}) {
  const { t } = useI18n()
  const stored = useLoad(loadDefaultAccess, onSignedOut)
  // Its own, so that a refusal shows in this panel and not in the list of agents.
  const action = useAction(onSignedOut)
  // null until the agent picks: what is stored, once it has arrived.
  const [chosen, setChosen] = useState<DefaultCustomerAccess['kind'] | null>(null)
  const id = useId()
  const kind = chosen ?? stored.data?.kind ?? null

  function save(event: FormEvent) {
    event.preventDefault()
    if (kind === null) return
    void action.run(() => setDefaultCustomerAccess({ kind })).then(async (ok) => {
      if (!ok) return
      await stored.reload()
      setChosen(null)
      onSaved()
    })
  }

  return (
    <section className="panel" aria-labelledby={`${id}-title`}>
      <h2 id={`${id}-title`}>{t('agents.defaultAccess')}</h2>
      <Problem error={stored.error} />
      {saved && chosen === null && <p className="done" role="status">{t('agents.defaultAccessChanged')}</p>}
      {stored.data ? (
        <form className="default-access" onSubmit={save}>
          <fieldset className="access-choice">
            <legend className="visually-hidden">{t('agents.defaultAccess')}</legend>
            <label>
              <input type="radio" name={`${id}-default`} checked={kind === 'all'} onChange={() => setChosen('all')} />
              {t('agents.allCustomers')}
            </label>
            <label>
              <input type="radio" name={`${id}-default`} checked={kind === 'none'} onChange={() => setChosen('none')} />
              {t('agents.noCustomers')}
            </label>
          </fieldset>
          <button type="submit" disabled={action.busy || kind === stored.data.kind}>{t('action.save')}</button>
        </form>
      ) : !stored.error && <p className="muted">{t('agents.loadingDefaultAccess')}</p>}
      <Problem error={action.error} />
      <p className="hint">{t('agents.defaultAccessHint')}</p>
    </section>
  )
}

/** All customers, or the names of the customers on the list. */
function CustomerAccessSummary({ access }: { access: CustomerAccessView }) {
  const { t } = useI18n()
  if (access.kind === 'all') return <>{t('agents.allCustomers')}</>
  if (access.customers.length === 0) return <span className="muted">{t('agents.noCustomers')}</span>
  return <>{access.customers.map((c) => c.name).join(', ')}</>
}

/** The choice between all customers and a list of customers, for one agent. */
function CustomerAccessEditor({ agent: a, action, onCancel, onSaved, onSignedOut }: {
  agent: AgentAccount
  /** Shared with the list, so that one change runs at a time. */
  action: Action
  onCancel: () => void
  /** Told how many of the agent's tickets lost them as their assignee. */
  onSaved: (unassigned: number) => Promise<void>
  onSignedOut: () => void
}) {
  const { t } = useI18n()
  const customers = useLoad(loadCustomers, onSignedOut)
  const [all, setAll] = useState(a.customer_access.kind === 'all')
  const [chosen, setChosen] = useState<string[]>(
    a.customer_access.kind === 'list' ? a.customer_access.customers.map((c) => c.id) : [])
  const id = useId()

  function save(event: FormEvent) {
    event.preventDefault()
    const access: CustomerAccessChange = all ? { kind: 'all' } : { kind: 'list', customer_ids: chosen }
    let unassigned = 0
    void action.run(async () => {
      unassigned = await setAgentCustomerAccess(a.id, access)
    }).then(async (ok) => {
      if (ok) await onSaved(unassigned)
    })
  }

  return (
    <form className="customer-access" onSubmit={save}>
      <fieldset className="access-choice">
        <legend>{t('agents.customerAccessOf', { name: a.name })}</legend>
        <label>
          <input type="radio" name={`${id}-access`} checked={all} onChange={() => setAll(true)} />
          {t('agents.allCustomers')}
        </label>
        <label>
          <input type="radio" name={`${id}-access`} checked={!all} onChange={() => setAll(false)} />
          {t('agents.listOfCustomers')}
        </label>
      </fieldset>
      {!all && (
        <>
          <Problem error={customers.error} />
          {customers.data ? (
            <ul className="permissions">
              {customers.data.map((c) => (
                <li key={c.id}>
                  <label>
                    <input type="checkbox" checked={chosen.includes(c.id)}
                      onChange={(e) => setChosen(e.target.checked ? [...chosen, c.id] : chosen.filter((x) => x !== c.id))} />
                    <span>
                      {c.name}
                      {c.is_help_desk && <> <span className="marker">{t('marker.helpDesk')}</span></>}
                      {c.offboarded_at && <> <span className="marker offboarded">{t('marker.offboarded')}</span></>}
                    </span>
                  </label>
                </li>
              ))}
            </ul>
          ) : !customers.error && <p className="muted">{t('customer.loading')}</p>}
          {chosen.length === 0 && <p className="hint">{t('agents.noCustomersHint')}</p>}
        </>
      )}
      <div className="move-foot">
        <button type="button" className="quiet" onClick={onCancel}>{t('action.cancel')}</button>
        <button type="submit" disabled={action.busy}>{t('action.save')}</button>
      </div>
    </form>
  )
}

/** The generated password, with a way to copy it; it is never shown again. */
function SecretNotice({ secret, onDismiss }: { secret: Secret; onDismiss: () => void }) {
  const { t } = useI18n()
  const [copied, setCopied] = useState(false)

  function copy() {
    // The clipboard is there only on a secure origin; the password can still be selected by hand.
    navigator.clipboard?.writeText(secret.password).then(() => setCopied(true), () => setCopied(false))
  }

  return (
    <section className="warning secret" role="status">
      <p>
        {secret.kind === 'added'
          ? t('agents.addedPassword', { name: secret.name, email: secret.email })
          : t('agents.resetDone', { name: secret.name, email: secret.email })}
      </p>
      <div className="secret-row">
        <code>{secret.password}</code>
        <button type="button" className="primary" onClick={copy}>{copied ? t('agents.copied') : t('agents.copy')}</button>
      </div>
      <p className="secret-warning">{t('agents.shownOnce')}</p>
      <div>
        <button type="button" className="quiet" onClick={onDismiss}>{t('agents.dismiss')}</button>
      </div>
    </section>
  )
}
