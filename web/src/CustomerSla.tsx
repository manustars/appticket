// The SLA tab of a customer's page: which SLA the customer has, what it says, and the two standard
// values with those of the customer's own (ADR 0019).
import { useId, useRef, useState, type FormEvent, type ReactNode } from 'react'
import {
  chooseCustomerSla, getCustomer, getSlaSettings, listSlas, Refused, setCustomerSlaValues,
  type ChosenSla, type CustomerDetail, type CustomerSlaValues, type Sla, type SlaContent, type SlaSettings,
} from './api/client'
import { Card } from './Card'
import { CompactSelect } from './CompactSelect'
import type { PartProps } from './Customers'
import { useI18n } from './i18n/context'
import { Problem } from './Problem'
import { closedDates, closedDaysWords, coverageWords, timesWords } from './slaWords'
import { useToast } from './toastContext'
import { useAction, useLoad } from './useAction'
import { usePoll } from './usePoll'

export function CustomerSla({ customer, readOnly, onChanged, onSignedOut }: PartProps) {
  // Who administers the SLAs changes them, and the standard values, while this page is open.
  const slas = useLoad(listSlas, onSignedOut)
  const settings = useLoad(getSlaSettings, onSignedOut)
  usePoll((ownRefresh) => Promise.all([slas.reload(ownRefresh), settings.reload(ownRefresh)]))
  // After a refusal what is shown may be out of date: the SLA chosen may be retired meanwhile.
  const outOfDate = async () => { await Promise.all([slas.reload(), settings.reload(), onChanged()]) }
  const parts = { customer, readOnly, onChanged, onSignedOut, outOfDate }
  return (
    <>
      <Problem error={slas.error ?? settings.error} />
      <div className="customer-details">
        <div>{slas.data && <Choice {...parts} slas={slas.data} />}</div>
        <div>{settings.data && <Values {...parts} settings={settings.data} />}</div>
      </div>
    </>
  )
}

interface CardProps extends PartProps {
  outOfDate: () => Promise<void>
}

/** A choice as the select holds it: `default`, `none` or an SLA's id. */
const heldChoice = ({ sla }: CustomerDetail) => (sla.choice === 'named' && sla.id ? sla.id : sla.choice)

const chosenSla = (choice: string): ChosenSla =>
  choice === 'default' || choice === 'none' ? { choice } : { choice: 'named', sla_id: choice }

function Choice({ customer: c, slas, readOnly, onChanged, onSignedOut, outOfDate }: CardProps & { slas: Sla[] }) {
  const { t } = useI18n()
  const action = useAction(onSignedOut)
  const toast = useToast()
  // What is picked and not saved yet, whose coverage and times are read before saving it.
  const [picked, setPicked] = useState<string | null>(null)
  const form = useRef<HTMLFormElement>(null)
  // Save goes off once nothing is left to save: the keyboard, if on it, goes back to the choice.
  const leaveSave = () => {
    if (form.current?.contains(document.activeElement)) form.current.querySelector('select')?.focus()
  }

  const held = heldChoice(c)
  const theDefault = slas.find((s) => s.is_default)
  // A retired SLA is not offered, but the one the customer has is shown for what it is: another
  // SLA may have taken its name.
  const offered = slas.filter((s) => !s.retired_at || s.id === held)
  const choices: { value: string; label: string }[] = [
    {
      value: 'default',
      label: theDefault ? t('customer.slaChoice.default', { name: theDefault.name }) : t('customer.slaChoice.defaultNoneYet'),
    },
    ...offered.map((s) => ({ value: s.id, label: s.retired_at ? t('customer.slaChoice.retired', { name: s.name }) : s.name })),
    { value: 'none', label: t('customer.slaNone') },
  ]
  // One picked and retired since is no longer among them: the customer's own shows again.
  const choice = choices.some(({ value }) => value === picked) ? picked! : held
  const sla = choice === 'default' ? theDefault : slas.find((s) => s.id === choice)

  function save(event: FormEvent) {
    event.preventDefault()
    if (action.busy || choice === held) return
    void action.run(async () => {
      try {
        await chooseCustomerSla(c.id, chosenSla(choice))
      } catch (e) {
        if (e instanceof Refused) {
          leaveSave()
          setPicked(null)
          await outOfDate()
        }
        throw e
      }
    }).then(async (ok) => {
      if (!ok) return
      leaveSave()
      toast({ message: t('customer.slaSaved') })
      await onChanged()
      setPicked(null)
    })
  }

  return (
    <Card title={t('customer.sla')}>
      {/* Not to a customer on a retired one: what its tickets take is not said here. It goes by the
          SLA the customer has, not the one picked, so that picking moves nothing above the select. */}
      {!slas.find((s) => s.id === held)?.retired_at && <p className="hint">{t('customer.slaHint')}</p>}
      {slas.length === 0 && <p className="notice">{t('customer.slaNoneExists')}</p>}
      {readOnly ? (
        <p>{choices.find(({ value }) => value === choice)?.label}</p>
      ) : (
        <form ref={form} className="saved-choice" onSubmit={save}>
          <CompactSelect label={t('customer.slaLabel')} value={choice} busy={action.busy}
            onChange={(value) => { action.clear(); setPicked(value) }}>
            {choices.map(({ value, label }) => <option key={value} value={value}>{label}</option>)}
          </CompactSelect>
          <button type="submit" disabled={choice === held}>{t('action.save')}</button>
        </form>
      )}
      <Problem error={action.error} />
      {sla?.retired_at && <p className="notice">{t('customer.slaRetired', { name: sla.name })}</p>}
      {sla ? <SlaSays content={sla.version.content} /> : slas.length > 0 && <p>{t('customer.slaNoTimes')}</p>}
      <p className="hint">{t('customer.slaChangeHint')}</p>
    </Card>
  )
}

/** The coverage, the closed days and the times of an SLA, in words. */
function SlaSays({ content }: { content: SlaContent }) {
  const i18n = useI18n()
  const { t, locale } = i18n
  const dates = closedDates(content, locale)
  return (
    <dl className="label-values">
      <div><dt>{t('customer.slaCoverage')}</dt><dd>{coverageWords(content, i18n)}</dd></div>
      <div>
        <dt>{t('customer.slaClosedDays')}</dt>
        <dd>
          {dates ? (
            <details>
              <summary>{closedDaysWords(content, i18n)}</summary>
              {dates}
            </details>
          ) : closedDaysWords(content, i18n)}
        </dd>
      </div>
      <div>
        <dt>{t('customer.slaTimes')}</dt>
        <dd>
          <ul className="sla-times">
            {timesWords(content, i18n).map(({ priority, words }) => (
              <li key={priority}><strong>{t(`priority.${priority}`)}</strong>: {words}</li>
            ))}
          </ul>
        </dd>
      </div>
    </dl>
  )
}

/** One of the two values while it is edited: the customer's own as typed, or null for the standard. */
type Edited = string | null

function Values({ customer: c, settings, readOnly, onChanged, onSignedOut, outOfDate }: CardProps & { settings: SlaSettings }) {
  const { t, rich } = useI18n()
  const action = useAction(onSignedOut)
  const toast = useToast()
  // Only what was edited: the other value follows the customer.
  const [draft, setDraft] = useState<{ share?: Edited; atRisk?: Edited }>({})
  const saveButton = useRef<HTMLButtonElement>(null)

  const written = (own: number | null | undefined): Edited => (own == null ? null : String(own))
  const held = { share: written(c.deadlines_to_respect_percent), atRisk: written(c.at_risk_below_percent) }
  const { share, atRisk } = { ...held, ...draft }
  const changed = share !== held.share || atRisk !== held.atRisk
  const edit = (change: typeof draft) => {
    action.clear()
    const edited = { ...draft, ...change }
    // One put back to what the customer has is no longer edited.
    if (edited.share === held.share) delete edited.share
    if (edited.atRisk === held.atRisk) delete edited.atRisk
    setDraft(edited)
  }

  function save(event: FormEvent) {
    event.preventDefault()
    if (action.busy || !changed) return
    const number = (value: Edited) => (value === null ? null : Number(value))
    void action.run(async () => {
      try {
        // The core takes both together: the one not edited goes as it is now, which another agent
        // may have changed since the page was read.
        const now = await getCustomer(c.id)
        const own: CustomerSlaValues = {
          deadlines_to_respect_percent: draft.share === undefined ? now.deadlines_to_respect_percent ?? null : number(draft.share),
          at_risk_below_percent: draft.atRisk === undefined ? now.at_risk_below_percent ?? null : number(draft.atRisk),
        }
        await setCustomerSlaValues(c.id, own)
      } catch (e) {
        if (e instanceof Refused) await outOfDate()
        throw e
      }
    }).then(async (ok) => {
      if (!ok) return
      // As for the choice: the keyboard does not stay on a Save with nothing left to save.
      if (document.activeElement === saveButton.current) saveButton.current?.form?.querySelector('input')?.focus()
      toast({ message: t('customer.slaValuesSaved') })
      await onChanged()
      setDraft({})
    })
  }

  const shared = { readOnly, busy: action.busy }
  return (
    <Card title={t('customer.slaValues')}>
      <p className="hint">{t('customer.slaValuesHint')}</p>
      <form className="sla-values" onSubmit={save}>
        <Value {...shared} own={share} standard={settings.deadlines_to_respect_percent} min={1}
          sentence={(value) => rich('customer.slaShare', { value })} onChange={(own) => edit({ share: own })} />
        <Value {...shared} own={atRisk} standard={settings.at_risk_below_percent} min={0}
          sentence={(value) => rich('customer.slaAtRisk', { value })} onChange={(own) => edit({ atRisk: own })} />
        {!readOnly && <button ref={saveButton} type="submit" disabled={!changed}>{t('action.save')}</button>}
      </form>
      <Problem error={action.error} />
    </Card>
  )
}

interface ValueProps {
  own: Edited
  standard: number
  min: number
  readOnly: boolean
  busy: boolean
  /** The sentence that says what the value is, with the value, or its field, in it. */
  sentence: (value: ReactNode) => ReactNode
  onChange: (own: Edited) => void
}

/** One of the two values, saying whether it is the standard one or the customer's own. */
function Value({ own, standard, min, readOnly, busy, sentence, onChange }: ValueProps) {
  const { t } = useI18n()
  const id = useId()
  const field = useRef<HTMLInputElement>(null)

  function backToTheStandard() {
    onChange(null)
    // The button that did it goes: the keyboard stays with the value.
    field.current?.focus()
  }

  return (
    <div>
      {readOnly ? <p>{sentence(<strong>{own ?? standard}</strong>)}</p> : (
        <label>
          {sentence(
            <input ref={field} type="number" required min={min} max={100} step={1} readOnly={busy}
              value={own ?? standard} aria-describedby={id} onChange={(e) => onChange(e.target.value)} />,
          )}
        </label>
      )}
      <p className="hint">
        <span id={id}>{own === null ? t('customer.slaValueStandard') : t('customer.slaValueOwn', { standard })}</span>
        {own !== null && !readOnly && (
          <> <button type="button" className="link" disabled={busy} onClick={backToTheStandard}>{t('customer.slaValueBack')}</button></>
        )}
      </p>
    </div>
  )
}
