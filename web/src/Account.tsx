// The signed-in agent's own account: who they are, their role, and changing their password if
// they have a local one.
import { useId, useState, type FormEvent } from 'react'
import { changeOwnPassword, notFromOwnPages, Refused } from './api/client'
import { Avatar } from './Avatar'
import { Card } from './Card'
import { useI18n } from './i18n/context'
import { PageHead } from './PageHead'
import { Problem } from './Problem'
import { useSession } from './session'
import { useToast } from './toastContext'
import { useAction } from './useAction'

/** The shortest password the core accepts. */
const minPasswordLength = 12

export function Account({ onSignedOut }: { onSignedOut: () => void }) {
  const { t } = useI18n()
  const { agent } = useSession()
  return (
    <div className="page narrow">
      <PageHead title={t('account.title')} />
      <Card className="account-who">
        <Avatar name={agent.name} large />
        <dl className="label-values">
          <div><dt>{t('account.name')}</dt><dd>{agent.name}</dd></div>
          <div><dt>{t('account.email')}</dt><dd>{agent.email}</dd></div>
          <div>
            <dt>{t('account.role')}</dt>
            <dd>{agent.administrator ? t('role.administrator') : agent.role_name}</dd>
          </div>
        </dl>
      </Card>
      {agent.has_local_password
        ? <ChangePassword onSignedOut={onSignedOut} />
        : <p className="hint">{t('account.noLocalPassword')}</p>}
    </div>
  )
}

/** What is wrong with the new password before asking the core; null when nothing is. */
type Invalid = 'short' | 'mismatch' | null

function ChangePassword({ onSignedOut }: { onSignedOut: () => void }) {
  const { t } = useI18n()
  const action = useAction(onSignedOut)
  const toast = useToast()
  const [current, setCurrent] = useState('')
  const [next, setNext] = useState('')
  const [repeat, setRepeat] = useState('')
  const [invalid, setInvalid] = useState<Invalid>(null)
  const [done, setDone] = useState(false)
  const id = useId()

  function submit(event: FormEvent) {
    event.preventDefault()
    setDone(false)
    const problem: Invalid = next.length < minPasswordLength ? 'short' : next !== repeat ? 'mismatch' : null
    setInvalid(problem)
    if (problem) {
      action.clear()
      return
    }
    void action.run(() => changeOwnPassword(current, next)).then((ok) => {
      if (!ok) return
      setCurrent('')
      setNext('')
      setRepeat('')
      setDone(true)
      toast({ message: t('account.changed') })
    })
  }

  return (
    <Card title={t('account.changePassword')}>
      <form className="stacked" onSubmit={submit}>
        <label>
          {t('account.currentPassword')}
          <input type="password" autoComplete="current-password" required value={current}
            onChange={(e) => setCurrent(e.target.value)} />
        </label>
        <label>
          {t('account.newPassword')}
          <input type="password" autoComplete="new-password" required value={next}
            aria-describedby={`${id}-hint`} onChange={(e) => setNext(e.target.value)} />
        </label>
        <p className="hint" id={`${id}-hint`}>{t('account.passwordHint', { count: minPasswordLength })}</p>
        <label>
          {t('account.repeatPassword')}
          <input type="password" autoComplete="new-password" required value={repeat}
            onChange={(e) => setRepeat(e.target.value)} />
        </label>
        {invalid === 'short' && (
          <p className="error" role="alert">{t('account.tooShort', { count: minPasswordLength })}</p>
        )}
        {invalid === 'mismatch' && <p className="error" role="alert">{t('account.mismatch')}</p>}
        <NotChanged error={action.error} />
        {/* The toast says it, and goes; the line stays, and is not said twice to screen readers. */}
        {done && <p className="done">{t('account.changed')}</p>}
        <div className="move-foot">
          <button type="submit" disabled={action.busy || !current || !next || !repeat}>
            {t('account.submit')}
          </button>
        </div>
      </form>
    </Card>
  )
}

/**
 * Why the core did not change the password, in the agent's language where the status says it: 403
 * for a wrong current password, unless it is the refusal of a request that does not come from the
 * help desk's own pages; 429 for too many failed sign-ins, which wrong ones count as.
 */
function NotChanged({ error }: { error: unknown }) {
  const { t } = useI18n()
  if (error instanceof Refused && error.status === 403 && !notFromOwnPages(error)) {
    return <p className="error" role="alert">{t('account.wrongCurrent')}</p>
  }
  if (error instanceof Refused && error.status === 429) {
    return (
      <p className="error" role="alert">
        {error.retryAfter === null
          ? t('signIn.tooManyFailures')
          : t('account.tooManyFailures', { count: Math.ceil(error.retryAfter / 60) })}
      </p>
    )
  }
  return <Problem error={error} />
}
