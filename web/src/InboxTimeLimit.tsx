// The inbox time limit (ADR 0019): the mark each message waiting in the inbox carries, the line
// above them that states the limit, and the card of the administration where it is set.
import { useRef, useState, type FormEvent } from 'react'
import {
  getInboxTimeLimit, listSlas, setInboxTimeLimit,
  type CurrentInboxTimeLimit, type InboxMessageTimeLimit, type Sla, type SlaTime,
} from './api/client'
import { Card } from './Card'
import { useI18n } from './i18n/context'
import type { I18n } from './i18n/translate'
import { timeLimitWords } from './inboxLimitWords'
import { Problem } from './Problem'
import { adminHref } from './route'
import { canInstallationWide, useSession } from './session'
import { closedDaysWords, coverageHoursWords, timeWords } from './slaWords'
import { StandingIcon } from './StandingIcon'
import { Tag } from './Tag'
import { useToast } from './toastContext'
import { useAction, useLoad } from './useAction'
import { usePoll } from './usePoll'

const tones = { in_time: undefined, near: 'warn', past: 'danger' } as const
const icons = { in_time: 'running', near: 'near', past: 'past' } as const

/** How much of the limit a message has left, or by how much it is past: an icon and its words. */
export function TimeLimitTag({ standing }: { standing: InboxMessageTimeLimit }) {
  const { t } = useI18n()
  return (
    <Tag tone={tones[standing.state]}>
      <span className="standing"><StandingIcon standing={icons[standing.state]} />{timeLimitWords(standing, t)}</span>
    </Tag>
  )
}

/** The limit, and the SLA in whose hours it counts, if any; kept current while they are shown. */
function useInboxTimeLimit(onSignedOut: () => void) {
  const limit = useLoad(getInboxTimeLimit, onSignedOut)
  const slas = useLoad(listSlas, onSignedOut)
  const { reload: reloadLimit } = limit
  const { reload: reloadSlas } = slas
  const reload = (ownRefresh = false) => Promise.all([reloadLimit(ownRefresh), reloadSlas(ownRefresh)])
  usePoll(reload)
  const known = limit.data && slas.data
    ? { ...limit.data, defaultSla: slas.data.find((s) => s.is_default) }
    : null
  return { known, error: limit.error ?? slas.error, reload }
}

/** In which hours the limit counts, `inCoverage` saying it of the default SLA, or why in none now. */
function countingWords(
  { can_be_counted: counted, defaultSla: sla }: CurrentInboxTimeLimit & { defaultSla: Sla | undefined },
  t: I18n['t'], inCoverage: (sla: Sla) => string,
): string {
  if (!sla) return t('inbox.limit.byTheClock')
  if (counted) return inCoverage(sla)
  return sla.version.content.coverage.length ? t('inbox.limit.settingsNotKnown') : t('inbox.limit.notCounted', { name: sla.name })
}

/** Who sets the limit: agents who manage SLAs and have access to all customers. */
function useSetsLimit() {
  return canInstallationWide(useSession(), 'slas.manage')
}

/** Above the messages: the limit, in which hours it counts and, for who sets it, where to. */
export function InboxTimeLimitLine({ onSignedOut }: { onSignedOut: () => void }) {
  const i18n = useI18n()
  const { t, rich } = i18n
  const { known, error } = useInboxTimeLimit(onSignedOut)
  const setsLimit = useSetsLimit()
  if (!known) return <Problem error={error} />
  const { limit } = known
  if (!limit) return null
  return (
    <div className="inbox-limit-line">
      <p>{rich('inbox.limit.each', { limit: <strong>{timeWords(limit, i18n)}</strong> })}</p>
      <p className="hint">
        {countingWords(known, t, ({ name }) => t('inbox.limit.inCoverage', { name }))}
      </p>
      {setsLimit && <a href={adminHref('mail')}>{t('inbox.limit.change')}</a>}
    </div>
  )
}

const units = ['minutes', 'hours'] as const

/** In the administration: the limit, set by who manages SLAs and read by who sees the mail's state. */
export function InboxTimeLimitCard({ onChanged, onSignedOut }: { onChanged: () => void; onSignedOut: () => void }) {
  const i18n = useI18n()
  const { t, rich } = i18n
  const { known, error, reload } = useInboxTimeLimit(onSignedOut)
  const setsLimit = useSetsLimit()
  const action = useAction(onSignedOut)
  const toast = useToast()
  // What was edited and not saved yet, the number with its unit; null follows the limit there is.
  const [draft, setDraft] = useState<{ amount: string; unit: SlaTime['unit'] } | null>(null)
  const form = useRef<HTMLFormElement>(null)

  if (!known) {
    return (
      <>
        <Problem error={error} />
        <p className="muted loading-line" role="status">{error === null ? t('inboxLimit.loading') : ''}</p>
      </>
    )
  }
  const { limit } = known
  const held = { amount: limit ? String(limit.amount) : '', unit: limit?.unit ?? 'hours' }
  const { amount, unit } = draft ?? held
  const edit = (change: Partial<typeof held>) => {
    action.clear()
    const edited = { amount, unit, ...change }
    // Put back to what is set, it is no longer edited.
    setDraft(edited.amount === held.amount && edited.unit === held.unit ? null : edited)
  }

  function change(to: SlaTime | null) {
    // Not by disabling the buttons, which would lose the keyboard's place when the core refuses.
    if (action.busy) return
    void action.run(() => setInboxTimeLimit(to)).then(async (ok) => {
      if (!ok) return
      // The button that did it goes off, or goes: the keyboard, unless the agent has moved on, goes
      // back to the number.
      const { activeElement } = document
      if (activeElement === document.body || form.current?.contains(activeElement)) form.current?.querySelector('input')?.focus()
      toast({ message: t(to ? 'inboxLimit.saved' : 'inboxLimit.removed') })
      onChanged()
      await reload()
      setDraft(null)
    })
  }

  function save(event: FormEvent) {
    event.preventDefault()
    if (draft && amount !== '') change({ amount: Number(amount), unit })
  }

  return (
    <Card title={t('inboxLimit.title')}>
      <Problem error={error} />
      <p className="hint">{t('inboxLimit.hint')}</p>
      {setsLimit ? (
        <form ref={form} className="inbox-limit" onSubmit={save}>
          <div>
            {rich('inboxLimit.field', {
              amount: (
                <input type="number" required min={1} max={unit === 'hours' ? 720 : 43_200} step={1} inputMode="numeric"
                  aria-label={t('inboxLimit.amount')} readOnly={action.busy} value={amount}
                  onChange={(e) => edit({ amount: e.target.value })} />
              ),
              unit: (
                <select aria-label={t('inboxLimit.unit')} value={unit} disabled={action.busy}
                  onChange={(e) => edit({ unit: units.find((u) => u === e.target.value) })}>
                  {units.map((u) => <option key={u} value={u}>{t(`inboxLimit.unit.${u}`, { count: Number(amount) })}</option>)}
                </select>
              ),
            })}
          </div>
          <button type="submit" disabled={!draft || amount === ''}>{t('action.save')}</button>
          {limit && (
            <button type="button" className="quiet" onClick={() => change(null)}>
              {t('inboxLimit.remove')}
            </button>
          )}
        </form>
      ) : limit && <p>{rich('inboxLimit.set', { limit: <strong>{timeWords(limit, i18n)}</strong> })}</p>}
      <Problem error={action.error} />
      {!limit && <p>{t('inboxLimit.none')}</p>}
      <p className="hint">
        {countingWords(known, t, ({ name, version: { content } }) => t('inboxLimit.coverage', {
          name, hours: coverageHoursWords(content, i18n), days: closedDaysWords(content, i18n),
        }))}
        {!setsLimit && <> {t('inboxLimit.whoChanges')}</>}
      </p>
    </Card>
  )
}
