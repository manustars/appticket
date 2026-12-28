// The help desk's SLAs and what the installation says for all of them (ADR 0019): the list of the
// SLAs, where the default is chosen, an SLA is retired and each opens on its own (SlaEditor.tsx), the
// two standard values, and the country and the time zone. Every agent who opens the administration reads it; who manages SLAs changes it.
import { Fragment, useEffect, useId, useRef, useState, type FormEvent, type ReactNode } from 'react'
import {
  changeSlaSettings, getSlaSettings, makeSlaDefault, Refused, retireSla,
  type Sla, type SlaSettings,
} from './api/client'
import { Card } from './Card'
import { countryName } from './countries'
import { useI18n } from './i18n/context'
import { Problem } from './Problem'
import { RowProblem } from './RowProblem'
import { go, newSlaHref, slaHref } from './route'
import { canInstallationWide, useSession } from './session'
import { SlaClosedDays, SlaTimes } from './SlaParts'
import { coverageWords } from './slaWords'
import { Tag } from './Tag'
import { useToast } from './toastContext'
import { useAction } from './useAction'
import { useSlas } from './useSlas'

interface PartProps {
  /** Whether the agent manages SLAs; else they only read. */
  manages: boolean
  /** Reads again what is shown, after a change or a refusal. */
  reload: () => Promise<unknown>
  /** After a change to what the inbox says: its time limit goes by the default SLA and the settings. */
  onChanged: () => void
  onSignedOut: () => void
}

export function AdminSla({ onChanged, onSignedOut }: { onChanged: () => void; onSignedOut: () => void }) {
  const { t } = useI18n()
  const manages = canInstallationWide(useSession(), 'slas.manage')
  const { slas, settings, error } = useSlas(onSignedOut)
  const parts = { manages, onChanged, onSignedOut }
  return (
    <>
      <Problem error={error} />
      {error === null && !(slas.data && settings.data) && (
        <p className="muted loading-line" role="status">{t('slas.loading')}</p>
      )}
      {!manages && <p className="hint">{t('slas.whoChanges')}</p>}
      {slas.data && <Slas {...parts} slas={slas.data} reload={slas.reload} />}
      {settings.data && (
        <div className="card-columns">
          <StandardValues {...parts} settings={settings.data} reload={settings.reload} />
          <CountryAndTimeZone {...parts} settings={settings.data} reload={settings.reload} />
        </div>
      )}
    </>
  )
}

function Slas({ slas, manages, reload, onChanged, onSignedOut }: PartProps & { slas: Sla[] }) {
  const { t } = useI18n()
  // One for the whole list, so that one change runs at a time.
  const action = useAction(onSignedOut)
  // The SLA the last change was about: its refusal shows under it.
  const [changing, setChanging] = useState<string | null>(null)
  const toast = useToast()
  const table = useRef<HTMLTableElement>(null)
  // Back from making an SLA (SlaEditor.tsx), the keyboard goes to its name, unless it went elsewhere.
  useEffect(() => {
    const made: unknown = window.history.state?.madeSla
    if (typeof made !== 'string') return
    window.history.replaceState(null, '')
    if (document.activeElement === document.body) {
      table.current?.querySelector<HTMLElement>(`[data-sla="${CSS.escape(made)}"] .sla-name`)?.focus()
    }
  }, [])

  /** After a change, or a refusal, the row's buttons may go: the keyboard, if on one, goes to its name. */
  function leaveButtons(id: string) {
    const row = table.current?.querySelector(`[data-sla="${id}"]`)
    if (row?.contains(document.activeElement)) row.querySelector<HTMLElement>('.sla-name')?.focus()
  }

  function change(sla: Sla, make: (id: string) => Promise<void>, done: string) {
    setChanging(sla.id)
    void action.run(async () => {
      try {
        await make(sla.id)
      } catch (e) {
        // What is shown may be out of date: another agent may have changed the default, say.
        if (e instanceof Refused) {
          leaveButtons(sla.id)
          await reload()
        }
        throw e
      }
    }).then(async (ok) => {
      if (!ok) return
      leaveButtons(sla.id)
      toast({ message: done })
      onChanged()
      await reload()
    })
  }

  // The buttons are not disabled during a change, which would lose the keyboard's place, but they do
  // nothing then.
  function makeDefault(sla: Sla) {
    if (!action.busy) change(sla, makeSlaDefault, t('slas.madeDefault', { name: sla.name }))
  }

  function retire(sla: Sla) {
    if (action.busy) return
    const { name, customers: count } = sla
    const question = count ? t('slas.confirmRetireInUse', { name, count }) : t('slas.confirmRetire', { name })
    if (window.confirm(question)) change(sla, retireSla, t('slas.retired', { name }))
  }

  return (
    <Card title={t('slas.title')} line={t('slas.line')} actions={manages && slas.length > 0 && (
      <button type="button" className="primary" onClick={() => go(newSlaHref)}>{t('slas.new')}</button>
    )}>
      {slas.length === 0 ? (
        <>
          <p className="notice">{t(manages ? 'slas.none' : 'slas.noneMadeByOthers')}</p>
          {manages && (
            <div className="saved-choice">
              <button type="button" className="primary" onClick={() => go(newSlaHref)}>{t('slas.first')}</button>
              <span className="hint">{t('slas.firstHint')}</span>
            </div>
          )}
        </>
      ) : (
        <>
          <div className="table-scroll">
            <table ref={table} className="data slas">
              <thead>
                <tr>
                  <th>{t('slas.name')}</th>
                  <th>{t('customer.slaCoverage')}</th>
                  <th>{t('customer.slaTimes')}</th>
                  <th className="figure">{t('slas.customers')}</th>
                </tr>
              </thead>
              <tbody>
                {slas.map((sla) => (
                  <Fragment key={sla.id}>
                  <SlaRow sla={sla} manages={manages} busy={action.busy}
                    onMakeDefault={() => makeDefault(sla)} onRetire={() => retire(sla)} />
                  {changing === sla.id && <RowProblem error={action.error} columns={4} />}
                  </Fragment>
                ))}
              </tbody>
            </table>
          </div>
          <p className="hint">{t('slas.hint')}</p>
        </>
      )}
    </Card>
  )
}

function SlaRow({ sla, manages, busy, onMakeDefault, onRetire }: {
  sla: Sla
  manages: boolean
  busy: boolean
  onMakeDefault: () => void
  onRetire: () => void
}) {
  const i18n = useI18n()
  const { t, formatTime, formatNumber } = i18n
  const { name, version: { content } } = sla
  return (
    <tr data-sla={sla.id} className={sla.retired_at ? 'retired' : ''}>
      <td>
        <a className="sla-name" href={slaHref(sla.id)}>{name}</a>
        {sla.is_default && <> <Tag tone="accent">{t('slas.default')}</Tag></>}
        {sla.retired_at && <> <Tag tone="ended">{t('slas.retiredOn', { date: formatTime(sla.retired_at) })}</Tag></>}
        {/* Under the name, so that a narrow window shows them without scrolling the table. The
            default is not retired, which the line under the table says, nor is a retired SLA made
            the default. */}
        {manages && !sla.is_default && !sla.retired_at && (
          <span className="cell-actions">
            <button type="button" className="link" aria-disabled={busy || undefined}
              aria-label={t('slas.makeDefaultNamed', { name })} onClick={onMakeDefault}>
              {t('slas.makeDefault')}
            </button>
            <button type="button" className="link danger" aria-disabled={busy || undefined}
              aria-label={t('slas.retireNamed', { name })} onClick={onRetire}>
              {t('slas.retire')}
            </button>
          </span>
        )}
      </td>
      <td className="coverage">
        {coverageWords(content, i18n)}
        <div className="muted">
          <SlaClosedDays content={content} say={(days) => t('slas.closedDays', { days })} />
        </div>
      </td>
      <td className="times"><SlaTimes content={content} /></td>
      <td className="figure">{formatNumber(sla.customers)}</td>
    </tr>
  )
}

type Country = SlaSettings['country']

/** The settings as their fields hold them: the numbers as typed. */
type Typed = Record<keyof SlaSettings, string> & { country: Country }

/**
 * A form for some of the installation's settings. The core takes them all together: those not edited
 * go as they are when it is saved, which another agent may have changed since the page was read.
 */
function useSettingsForm({ settings, reload, onChanged, onSignedOut }: PartProps & { settings: SlaSettings }, saved: string) {
  const action = useAction(onSignedOut)
  const toast = useToast()
  // Only what was edited: the rest follows the settings there are.
  const [draft, setDraft] = useState<Partial<Typed>>({})
  const form = useRef<HTMLFormElement>(null)
  const held: Typed = {
    country: settings.country,
    time_zone: settings.time_zone,
    deadlines_to_respect_percent: String(settings.deadlines_to_respect_percent),
    at_risk_below_percent: String(settings.at_risk_below_percent),
  }
  const changed = (Object.keys(draft) as (keyof Typed)[]).some((field) => draft[field] !== held[field])

  function edit<Field extends keyof Typed>(field: Field, value: Typed[Field]) {
    action.clear()
    const edited = { ...draft, [field]: value }
    // One put back to what is set is no longer edited.
    if (value === held[field]) delete edited[field]
    setDraft(edited)
  }

  function save(event: FormEvent) {
    event.preventDefault()
    if (action.busy || !changed) return
    void action.run(async () => {
      const now = await getSlaSettings()
      const { country, time_zone: zone, deadlines_to_respect_percent: share, at_risk_below_percent: atRisk } = draft
      try {
        await changeSlaSettings({
          country: country ?? now.country,
          time_zone: zone?.trim() ?? now.time_zone,
          deadlines_to_respect_percent: share === undefined ? now.deadlines_to_respect_percent : Number(share),
          at_risk_below_percent: atRisk === undefined ? now.at_risk_below_percent : Number(atRisk),
        })
      } catch (e) {
        if (e instanceof Refused) await reload()
        throw e
      }
    }).then(async (ok) => {
      if (!ok) return
      // Save goes off with nothing left to save: the keyboard, if on it, goes back to the first field.
      const { activeElement } = document
      if (activeElement instanceof HTMLButtonElement && form.current?.contains(activeElement)) {
        form.current.querySelector<HTMLElement>('input, select')?.focus()
      }
      toast({ message: saved })
      onChanged()
      await reload()
      setDraft({})
    })
  }

  return { form, typed: { ...held, ...draft }, changed, edit, save, busy: action.busy, error: action.error }
}

function StandardValues(props: PartProps & { settings: SlaSettings }) {
  const { t, rich } = useI18n()
  const { form, typed, changed, edit, save, busy, error } = useSettingsForm(props, t('slas.valuesSaved'))
  const value = (field: 'deadlines_to_respect_percent' | 'at_risk_below_percent', min: number, sentence: (value: ReactNode) => ReactNode) => (
    props.manages ? (
      <label>
        {sentence(
          <input type="number" required min={min} max={100} step={1} readOnly={busy}
            value={typed[field]} onChange={(e) => edit(field, e.target.value)} />,
        )}
      </label>
    ) : <p>{sentence(<strong>{typed[field]}</strong>)}</p>
  )
  return (
    <Card title={t('slas.values')}>
      <form ref={form} className="sla-values" onSubmit={save}>
        {value('deadlines_to_respect_percent', 1, (value) => rich('customer.slaShare', { value }))}
        {value('at_risk_below_percent', 0, (value) => rich('customer.slaAtRisk', { value }))}
        {props.manages && <button type="submit" disabled={!changed}>{t('action.save')}</button>}
      </form>
      <Problem error={error} />
      <p className="hint">{t('slas.valuesHint')}</p>
    </Card>
  )
}

/**
 * The countries whose national holidays the product knows. Written as the set of them all, so that
 * one the core adds fails type-checking here until it is listed.
 */
const countriesKnown = Object.keys({ IT: true } satisfies Record<Country, true>) as Country[]

function CountryAndTimeZone(props: PartProps & { settings: SlaSettings }) {
  const { t, locale } = useI18n()
  const { form, typed, changed, edit, save, busy, error } = useSettingsForm(props, t('slas.countryAndTimeZoneSaved'))
  const id = useId()
  // Suggestions: the time zones the browser knows, if it lists them. Which there are is the core's to
  // say.
  const [timeZones] = useState<string[]>(() => Intl.supportedValuesOf?.('timeZone') ?? [])
  return (
    <Card title={t('slas.countryAndTimeZone')}>
      {props.manages ? (
        <form ref={form} className="stacked country-time-zone" onSubmit={save}>
          <label>
            {t('slas.country')}
            <select value={typed.country} onChange={(e) => {
              const country = countriesKnown.find((code) => code === e.target.value)
              if (country && !busy) edit('country', country)
            }}>
              {countriesKnown.map((code) => <option key={code} value={code}>{countryName(locale, code)}</option>)}
            </select>
          </label>
          <label>
            {t('slas.timeZone')}
            <input required list={`${id}-zones`} aria-describedby={`${id}-hint`} autoComplete="off" autoCapitalize="none"
              spellCheck={false} readOnly={busy} value={typed.time_zone} onChange={(e) => edit('time_zone', e.target.value)} />
          </label>
          <datalist id={`${id}-zones`}>
            {timeZones.map((zone) => <option key={zone} value={zone} />)}
          </datalist>
          <p className="hint" id={`${id}-hint`}>{t('slas.timeZoneHint')}</p>
          <div><button type="submit" disabled={!changed}>{t('action.save')}</button></div>
        </form>
      ) : (
        <dl className="label-values">
          <div><dt>{t('slas.country')}</dt><dd>{countryName(locale, typed.country)}</dd></div>
          <div><dt>{t('slas.timeZone')}</dt><dd>{typed.time_zone}</dd></div>
        </dl>
      )}
      <Problem error={error} />
      <p className="hint">{t('slas.countryAndTimeZoneHint')}</p>
    </Card>
  )
}
