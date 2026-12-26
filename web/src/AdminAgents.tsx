// The help desk's agents: their role, their customer access, how they sign in and whether they still
// work there, and the customer access new agents get.
import { Fragment, useId, useRef, useState, type FormEvent } from 'react'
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
import { Card } from './Card'
import { CompactSelect } from './CompactSelect'
import { useI18n } from './i18n/context'
import { ShortInstant } from './Instant'
import { Problem } from './Problem'
import { Segmented } from './Segmented'
import { covers, roleLabel, useSession, type Session } from './session'
import { Tag } from './Tag'
import { useAction, useLoad, type Action } from './useAction'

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

/** Brings a refusal into view as it comes, when its row is the last one in the window. */
const showWhole = (refusal: HTMLElement | null) => refusal?.scrollIntoView({ block: 'nearest' })

export function AdminAgents({ onSignedOut }: { onSignedOut: () => void }) {
  const { t, formatTime } = useI18n()
  const session = useSession()
  const agents = useLoad(loadAgents, onSignedOut)
  const roles = useLoad(loadRoles, onSignedOut)
  // One for the whole card, so that one change runs at a time.
  const action = useAction(onSignedOut)
  // Whose change the last one was, an agent's id or 'add': its refusal shows there.
  const [changing, setChanging] = useState<string | null>(null)
  // Kept above the list, so that reloading it after the change does not lose the password.
  const [secret, setSecret] = useState<Secret | null>(null)
  const [done, setDone] = useState<Done | null>(null)
  // The agent whose customer access is being changed, below their row.
  const [editingAccess, setEditingAccess] = useState<string | null>(null)
  const accessButton = useRef<HTMLButtonElement>(null)
  // The form that adds an agent opens from the card's action. Closing either form gives the
  // keyboard back to the button that opened it.
  const [adding, setAdding] = useState(false)
  const addButton = useRef<HTMLButtonElement>(null)
  // Those who work at the help desk first, deactivated ones after them.
  const rows = agents.data
    ? [...agents.data.filter((a) => !a.deactivated_at), ...agents.data.filter((a) => a.deactivated_at)]
    : null

  /** Whether the signed-in agent may act on `a`: they hold every permission of `a`'s role. */
  function canActOn(a: AgentAccount): boolean {
    const role = roles.data?.find((r) => r.id === a.role_id)
    return role ? canGive(session, role) : false
  }

  /** The card's action, for a change of `whose`: only their part of the card has its refusal. */
  function actionOf(whose: string): Action {
    return {
      ...action,
      error: changing === whose ? action.error : null,
      run: (change) => {
        setChanging(whose)
        return action.run(change)
      },
    }
  }

  function closeAdding() {
    setAdding(false)
    action.clear()
    addButton.current?.focus()
  }

  function closeAccess() {
    setEditingAccess(null)
    action.clear()
    accessButton.current?.focus()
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
    void actionOf(a.id).run(() => setAgentRole(a.id, roleId)).then(() => changed(own))
  }

  function reset(a: AgentAccount) {
    if (!window.confirm(t('agents.confirmReset', { name: a.name }))) return
    setDone(null)
    let password = ''
    void actionOf(a.id).run(async () => {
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
    void actionOf(a.id).run(async () => {
      unassigned = await deactivateAgent(a.id)
    }).then(async (ok) => {
      if (ok) setDone({ kind: 'deactivated', name: a.name, unassigned })
      await changed(false)
    })
  }

  function reactivate(a: AgentAccount) {
    void actionOf(a.id).run(() => reactivateAgent(a.id)).then(async (ok) => {
      if (ok) setDone({ kind: 'reactivated', name: a.name })
      await changed(false)
    })
  }

  function removePassword(a: AgentAccount) {
    if (!window.confirm(t('agents.confirmRemovePassword', { name: a.name }))) return
    setDone(null)
    void actionOf(a.id).run(() => removeAgentPassword(a.id)).then(async (ok) => {
      if (ok) setDone({ kind: 'passwordRemoved', name: a.name })
      await changed(false)
    })
  }

  function unlink(a: AgentAccount) {
    if (!window.confirm(t('agents.confirmUnlink', { name: a.name }))) return
    setDone(null)
    void actionOf(a.id).run(() => unlinkAgentIdentity(a.id)).then(async (ok) => {
      if (ok) setDone({ kind: 'unlinked', name: a.name })
      await changed(false)
    })
  }

  return (
    <>
      {secret && <SecretNotice secret={secret} onDismiss={() => setSecret(null)} />}
      {/* What new agents get is confirmed in its own card. */}
      {done && done.kind !== 'defaultAccessChanged' && (
        <p className="done" role="status">
          {done.kind === 'deactivated' || done.kind === 'customerAccessChanged'
            ? t(`agents.${done.kind}`, { name: done.name, count: done.unassigned })
            : t(`agents.${done.kind}`, { name: done.name })}
        </p>
      )}
      <Card title={t('agents.title')} actions={
        // Not disabled during a change, so that it keeps the keyboard, but it does nothing then: a
        // form closed before its answer would lose the refusal.
        <button ref={addButton} type="button" className="primary" aria-expanded={adding}
          aria-disabled={action.busy || undefined}
          onClick={() => {
            if (action.busy) return
            if (adding) closeAdding()
            else { action.clear(); setAdding(true) }
          }}>
          {t('agents.add')}
        </button>
      }>
        <Problem error={agents.error ?? roles.error} />
        {adding && (
          <AddAgent roles={roles.data} session={session} action={actionOf('add')} onCancel={closeAdding}
            onAdded={async (added) => {
              setDone(null)
              setSecret(added)
              closeAdding()
              await agents.reload()
            }} />
        )}
        {rows && rows.length > 0 && (
          <div className="table-scroll">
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
                // The editor, while open, shows the refusals of the agent's changes itself.
                const accessOpen = mayChangeAccess && editingAccess === a.id
                return (
                  <Fragment key={a.id}>
                  <tr className={a.deactivated_at ? 'retired' : ''}>
                    <td>
                      <strong>{a.name}</strong>
                      {own && <> <Tag>{t('agents.you')}</Tag></>}
                      {a.deactivated_at && (
                        <> <Tag tone="ended">{t('agents.deactivatedOn', { date: formatTime(a.deactivated_at) })}</Tag></>
                      )}
                      {/* The address under the name, broken only before its @ when it must be. */}
                      <span className="address">{a.email.replace(/@.*/, '')}<wbr />{a.email.replace(/^[^@]*/, '')}</span>
                    </td>
                    <td>
                      {may && !a.deactivated_at && roles.data ? (
                        <CompactSelect label={t('agents.role')} name={t('agents.roleOf', { name: a.name })}
                          value={a.role_id} busy={action.busy} onChange={(roleId) => changeRole(a, roleId)}>
                          {givable.map((r) => <option key={r.id} value={r.id}>{roleLabel(t, r)}</option>)}
                        </CompactSelect>
                      ) : (
                        roleLabel(t, { administrator: a.administrator, name: a.role_name })
                      )}
                    </td>
                    <td>
                      <CustomerAccessSummary access={a.customer_access} />
                      {mayChangeAccess && (
                        <>
                          {' '}
                          <button ref={accessOpen ? accessButton : undefined} type="button" className="link"
                            disabled={action.busy} aria-expanded={accessOpen}
                            onClick={() => {
                              if (accessOpen) { closeAccess(); return }
                              setDone(null)
                              action.clear()
                              setEditingAccess(a.id)
                            }}>
                            {t('agents.changeCustomerAccess')}
                          </button>
                        </>
                      )}
                    </td>
                    <td>
                      {t(signsInWith(a))}
                      {/* One's own password is changed from one's account. */}
                      {may && !own && !a.deactivated_at && (
                        <span className="sign-in-actions">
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
                        </span>
                      )}
                    </td>
                    <td className="when">
                      {a.last_signed_in_at ? <ShortInstant at={a.last_signed_in_at} /> : <span className="muted">{t('agents.neverSignedIn')}</span>}
                    </td>
                    <td className="row-actions">
                      {/* One does not deactivate oneself. */}
                      {may && !own && !a.deactivated_at && (
                        <button type="button" className="link danger" disabled={action.busy} onClick={() => deactivate(a)}>
                          {t('agents.deactivate')}
                        </button>
                      )}
                      {may && a.deactivated_at && (
                        <button type="button" className="link" disabled={action.busy} onClick={() => reactivate(a)}>
                          {t('agents.reactivate')}
                        </button>
                      )}
                    </td>
                  </tr>
                  {actionOf(a.id).error !== null && !accessOpen && (
                    <tr className="row-error">
                      <td colSpan={6}>
                        <div ref={showWhole}><Problem error={action.error} /></div>
                      </td>
                    </tr>
                  )}
                  {accessOpen && (
                    <tr>
                      <td colSpan={6}>
                        <CustomerAccessEditor agent={a} action={actionOf(a.id)} onSignedOut={onSignedOut}
                          onCancel={closeAccess}
                          onSaved={async (unassigned) => {
                            const button = accessButton.current
                            setEditingAccess(null)
                            setDone({ kind: 'customerAccessChanged', name: a.name, unassigned })
                            await changed(false)
                            // Only now can the button have the keyboard, disabled as it was during
                            // the change; not if the agent has gone on to something else.
                            if (document.activeElement === document.body) button?.focus()
                          }} />
                      </td>
                    </tr>
                  )}
                  </Fragment>
                )
              })}
            </tbody>
          </table>
          </div>
        )}
        <p className="hint">{t('agents.handOutHint')}</p>
        <p className="hint">{t('agents.customerAccessHint')}</p>
        <p className="hint">{t('agents.signInHint')}</p>
      </Card>
      <DefaultAccess saved={done?.kind === 'defaultAccessChanged'} onSignedOut={onSignedOut}
        onSaved={() => setDone({ kind: 'defaultAccessChanged' })} />
    </>
  )
}

function AddAgent({ roles, session, action, onCancel, onAdded }: {
  roles: Role[] | null
  session: Session
  action: Action
  onCancel: () => void
  onAdded: (secret: Secret) => Promise<void>
}) {
  const { t } = useI18n()
  const [email, setEmail] = useState('')
  const [name, setName] = useState('')
  // null until the agent picks: the default role, once the roles have arrived.
  const [chosen, setChosen] = useState<string | null>(null)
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
      if (ok) await onAdded({ kind: 'added', ...added, password })
    })
  }

  return (
    <>
      <form className="inline-form" aria-label={t('agents.add')} onSubmit={submit}>
        <label>
          {t('agents.email')}
          <input type="email" required autoFocus value={email} placeholder={t('agents.emailPlaceholder')}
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
        <button type="button" className="quiet" disabled={action.busy} onClick={onCancel}>{t('action.cancel')}</button>
      </form>
      <Problem error={action.error} />
      <p className="hint">{t('agents.addHint')}</p>
    </>
  )
}

/** The customer access new agents get, set beside the default role: all customers or none. */
function DefaultAccess({ saved, onSignedOut, onSaved }: {
  /** Whether the last change on the page was saving it, which this card confirms. */
  saved: boolean
  onSignedOut: () => void
  onSaved: () => void
}) {
  const { t } = useI18n()
  const stored = useLoad(loadDefaultAccess, onSignedOut)
  // Its own, so that a refusal shows in this card and not in the list of agents.
  const action = useAction(onSignedOut)
  // null until the agent picks: what is stored, once it has arrived.
  const [chosen, setChosen] = useState<DefaultCustomerAccess['kind'] | null>(null)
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
    <Card title={t('agents.defaultAccess')}>
      <Problem error={stored.error} />
      {saved && chosen === null && <p className="done" role="status">{t('agents.defaultAccessChanged')}</p>}
      {stored.data && kind ? (
        <form className="saved-choice" onSubmit={save}>
          <Segmented label={t('agents.defaultAccess')} value={kind} onChange={setChosen} segments={[
            { value: 'all', label: t('agents.allCustomers') },
            { value: 'none', label: t('agents.noCustomers') },
          ]} />
          <button type="submit" disabled={action.busy || kind === stored.data.kind}>{t('action.save')}</button>
        </form>
      ) : !stored.error && <p className="muted">{t('agents.loadingDefaultAccess')}</p>}
      <Problem error={action.error} />
      <p className="hint">{t('agents.defaultAccessHint')}</p>
    </Card>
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
    <form className="customer-access" aria-labelledby={`${id}-of`} onSubmit={save}>
      <div className="access-choice">
        <p id={`${id}-of`}>{t('agents.customerAccessOf', { name: a.name })}</p>
        <Segmented label={t('agents.customerAccess')} value={all ? 'all' : 'list'}
          onChange={(kind) => setAll(kind === 'all')} segments={[
            { value: 'all', label: t('agents.allCustomers') },
            { value: 'list', label: t('agents.listOfCustomers') },
          ]} />
      </div>
      {!all && (
        <>
          <Problem error={customers.error} />
          {customers.data ? (
            <ul className="checks">
              {customers.data.map((c) => (
                <li key={c.id}>
                  <label>
                    <input type="checkbox" checked={chosen.includes(c.id)}
                      onChange={(e) => setChosen(e.target.checked ? [...chosen, c.id] : chosen.filter((x) => x !== c.id))} />
                    <span>
                      {c.name}
                      {c.is_help_desk && <> <Tag>{t('marker.helpDesk')}</Tag></>}
                      {c.offboarded_at && <> <Tag tone="ended">{t('marker.offboarded')}</Tag></>}
                    </span>
                  </label>
                </li>
              ))}
            </ul>
          ) : !customers.error && <p className="muted">{t('customer.loading')}</p>}
          {chosen.length === 0 && <p className="hint">{t('agents.noCustomersHint')}</p>}
        </>
      )}
      <Problem error={action.error} />
      <div className="move-foot">
        <button type="button" className="quiet" disabled={action.busy} onClick={onCancel}>{t('action.cancel')}</button>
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
