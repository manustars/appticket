// An SLA in the administration, at an address of its own (slaHref in route.ts): who manages SLAs makes
// and edits it here, and the others, or anyone once it is retired, read all of what it says. While the
// help desk has none, the one to make is proposed with example values. The rules of the form are in
// slaDraft.ts.
import { useCallback, useEffect, useId, useRef, useState, type FormEvent, type ReactNode } from 'react'
import { flushSync } from 'react-dom'
import {
  createSla, editSla, getSlaSettings, listSlas, Refused, renameSla, type Priority, type Sla, type SlaSettings,
} from './api/client'
import { Card } from './Card'
import { countryName } from './countries'
import { useI18n } from './i18n/context'
import { PageHead } from './PageHead'
import { Problem } from './Problem'
import { hoursAndMinutes } from './queue'
import { adminHref, go, holdAddress, replace } from './route'
import { canInstallationWide, useSession } from './session'
import {
  contentOf, draftOf, emptyDraft, firstContent, followSla, placeOf, problemsOf, saysTheSame, timeKinds, timeUnits,
  withClosedDay, worthOf, type Edits, type Field, type Hours, type SlaDraft, type TimeDraft, type TimeKind, type Weekday,
} from './slaDraft'
import { closedDates, closedDaysWords, coverageWords, dayFormat, dayName, priorities, week } from './slaWords'
import { SlaTimes } from './SlaParts'
import { Tag } from './Tag'
import { useToast } from './toastContext'
import { useAction, useLoad } from './useAction'
import { focusFirstInput, useKeyboardPlace } from './useKeyboardPlace'
import { usePoll } from './usePoll'
import { WaitingButton } from './WaitingButton'

interface Props {
  /** The SLA's id, or `new` for one to make. */
  item: string
  /** After a change to what the inbox says: its time limit goes by the default SLA. */
  onChanged: () => void
  onSignedOut: () => void
}

export function SlaEditor({ item, onChanged, onSignedOut }: Props) {
  const { t } = useI18n()
  const manages = canInstallationWide(useSession(), 'slas.manage')
  const slas = useLoad(listSlas, onSignedOut)
  const settings = useLoad(getSlaSettings, onSignedOut)
  // Another agent may change them while this page is open.
  usePoll((ownRefresh) => Promise.all([slas.reload(ownRefresh), settings.reload(ownRefresh)]))
  const back = { href: adminHref('sla'), label: t('slaEditor.back') }
  const error = slas.error ?? settings.error
  const sla = slas.data?.find(({ id }) => id === item) ?? null
  const isNew = item === 'new'

  if (!slas.data || !settings.data) {
    return (
      <>
        <PageHead title={t('admin.title')} back={back} />
        <Problem error={error} />
        {error === null && <p className="muted loading-line" role="status">{t('slas.loading')}</p>}
      </>
    )
  }
  if (isNew ? !manages : !sla) {
    return (
      <>
        <PageHead title={t('admin.title')} back={back} />
        <Problem error={error} />
        <p className="notice">{t(isNew ? 'slas.whoChanges' : 'slaEditor.notFound')}</p>
      </>
    )
  }
  const parts = { settings: settings.data, back, unreadable: <Problem error={error} /> }
  if (sla && (!manages || sla.retired_at)) return <Reading {...parts} sla={sla} manages={manages} />
  return (
    <Form {...parts} sla={sla} first={slas.data.length === 0} reload={slas.reload} onChanged={onChanged}
      onSignedOut={onSignedOut} />
  )
}

interface PartProps {
  settings: SlaSettings
  back: { href: string; label: string }
  /** What went wrong reading it again, if anything. */
  unreadable: ReactNode
}

/** All of what an SLA says, in words. */
function Reading({ sla, manages, settings, back, unreadable }: PartProps & { sla: Sla; manages: boolean }) {
  const i18n = useI18n()
  const { t, locale, formatTime } = i18n
  const { name, version: { content } } = sla
  const dates = closedDates(content, locale)
  return (
    <>
      <PageHead title={t('slaEditor.title', { name })} back={back} line={<>
        {sla.is_default && <Tag tone="accent">{t('slas.default')}</Tag>}
        {sla.retired_at && <Tag tone="ended">{t('slas.retiredOn', { date: formatTime(sla.retired_at) })}</Tag>}
      </>} />
      {unreadable}
      <p className="notice" role="status">{t(manages ? 'slaEditor.retired' : 'slas.whoChanges')}</p>
      <div className="sla-editor">
        <div>
          <Card title={t('slaEditor.coverage')} line={t('slaEditor.coverageLine')}>
            <dl className="label-values">
              <div><dt>{t('slaEditor.hours')}</dt><dd>{coverageWords(content, i18n)}</dd></div>
              <div>
                <dt>{t('slaEditor.closedDays')}</dt>
                <dd>
                  {closedDaysWords(content, i18n)}
                  {content.national_holidays_closed && ` (${countryName(locale, settings.country)})`}
                  {dates && <div className="muted">{dates}</div>}
                </dd>
              </div>
            </dl>
            {content.coverage.length > 0 && <Worth draft={draftOf(content)} />}
          </Card>
          <Card title={t('slaEditor.times')} line={t('slaEditor.timesLineRead')}>
            <SlaTimes content={content} />
            <p className="hint">{t('slaEditor.timesHint')}</p>
            <p className="hint">{t('slaEditor.whoHasThem')}</p>
          </Card>
        </div>
        <WhenItStops />
      </div>
    </>
  )
}

/** What a working day of the coverage is worth, and how many hours a week has. */
function Worth({ draft }: { draft: SlaDraft }) {
  const { t } = useI18n()
  const worth = worthOf(draft)
  const words = (minutes: number) => hoursAndMinutes(minutes * 60_000, t)
  return (
    <p className="hint" role="status">
      {worth ? t('slaEditor.worth', { day: words(worth.day), week: words(worth.week) }) : t('slaEditor.worthNone')}
    </p>
  )
}

function WhenItStops() {
  const { t } = useI18n()
  return (
    <Card title={t('slaEditor.stops')}>
      <p>{t('slaEditor.stopsWaiting')}</p>
      <p>{t('slaEditor.stopsAgain')}</p>
      <p className="hint">{t('slaEditor.stopsResolved')}</p>
      <p className="hint">{t('slaEditor.stopsPriority')}</p>
      <p className="hint">{t('slaEditor.stopsFirst')}</p>
    </Card>
  )
}

/** Brings what is said above the form into view as it comes: Enter saves from any field. */
const showWhole = (said: HTMLElement | null) => said?.scrollIntoView({ block: 'nearest' })

/**
 * The form. Nothing is saved until Save is pressed, and leaving asks first once something was
 * changed. What of it cannot be sent, or was refused by the core, is said beside the field it is
 * about, which takes the keyboard.
 */
function Form({ sla, first, settings, back, unreadable, reload, onChanged, onSignedOut }: PartProps & {
  /** The SLA as it reads now; null for one to make. */
  sla: Sla | null
  /** Whether the help desk has no SLA; read as the form opens. */
  first: boolean
  reload: () => Promise<unknown>
  onChanged: () => void
  onSignedOut: () => void
}) {
  const { t, locale, errorText } = useI18n()
  const action = useAction(onSignedOut)
  const toast = useToast()
  const [proposed] = useState(first && !sla)
  const [start] = useState(() => ({
    name: proposed ? t('slaEditor.firstName') : '',
    draft: proposed ? draftOf(firstContent) : emptyDraft,
  }))
  // What was edited and not saved yet; null follows the SLA.
  const [typedName, setTypedName] = useState<string | null>(null)
  const [edits, setEdits] = useState<Edits | null>(null)
  const [newDay, setNewDay] = useState('')
  // What the closed days are asked to put right, said until they are edited again.
  const [dayProblem, setDayProblem] = useState<string | null>(null)
  // What cannot be sent is said once Save was pressed, and from then on as it is typed.
  const [asked, setAsked] = useState(false)
  const id = useId()
  const form = useRef<HTMLFormElement>(null)
  const dayField = useRef<HTMLInputElement>(null)
  const placeKeyboard = useKeyboardPlace()
  const { busy } = action

  const version = sla && { id: sla.version.id, content: sla.version.content }
  const heldName = sla?.name ?? start.name
  const name = typedName ?? heldName
  const { draft, changed: contentChanged, overtaken } = version ? followSla(edits, version)
    : { draft: edits?.draft ?? start.draft, changed: edits !== null && !saysTheSame(edits.draft, start.draft), overtaken: false }
  const nameChanged = name.trim() !== heldName
  const changed = nameChanged || contentChanged || newDay !== ''

  const { error } = action
  const place = error instanceof Refused ? placeOf(error.field, draft) : null
  const problems: Partial<Record<Field, string>> = {}
  if (asked) for (const [field, key] of Object.entries(problemsOf(name, draft))) problems[field as Field] = t(key)
  if (dayProblem) problems.closed_days = dayProblem
  if (place) problems[place] = errorText(error)

  // Leaving asks first; not once it is saved, and never while it is on its way, as whether it was
  // saved would not be known.
  const leaving = useRef(false)
  const mayLeave = useCallback(
    () => leaving.current || (!busy && window.confirm(t(sla ? 'slaEditor.confirmLeave' : 'slaEditor.confirmLeaveNew'))),
    [busy, sla, t])
  useEffect(() => (changed || busy ? holdAddress(mayLeave) : undefined), [changed, busy, mayLeave])

  // While it is on its way the form holds what is sent.
  function edit(change: Partial<SlaDraft>) {
    if (busy) return
    action.clear()
    // Edits another agent's version took the place of are over: these are on that version.
    const from = edits && draft === edits.draft ? edits.from : version
    setEdits({ draft: { ...draft, ...change }, from: from ?? { id: '', content: firstContent } })
  }
  function editName(typed: string) {
    if (busy) return
    action.clear()
    setTypedName(typed === heldName ? null : typed)
  }
  const editTime = (priority: Priority, change: Partial<SlaDraft['times'][Priority]>) =>
    edit({ times: { ...draft.times, [priority]: { ...draft.times[priority], ...change } } })

  function forget() {
    setTypedName(null)
    setEdits(null)
    setNewDay('')
    setDayProblem(null)
    setAsked(false)
    action.clear()
  }

  /** The keyboard goes to the first field with something to put right, once that is drawn. */
  const toProblem = () => form.current?.querySelector<HTMLElement>('[aria-invalid="true"]')?.focus()
  useEffect(() => {
    if (error) toProblem()
  }, [error])

  function save(event: FormEvent) {
    event.preventDefault()
    if (busy) return
    const notAdded = newDay !== '' || dayField.current?.validity.badInput
    if (notAdded || Object.keys(problemsOf(name, draft)).length > 0) {
      flushSync(() => {
        action.clear()
        setAsked(true)
        setDayProblem(notAdded ? t('slaEditor.dayNotAdded') : null)
      })
      toProblem()
      return
    }
    const from = document.activeElement
    const called = name.trim()
    const content = contentOf(draft)
    let renamed = false
    let overtakenNow = false
    void action.run(async () => {
      if (!sla) {
        await createSla(called, content)
        return
      }
      try {
        if (contentChanged) {
          // Another agent's change that this page does not show yet is said before it is replaced.
          const now = (await listSlas()).find((other) => other.id === sla.id)
          if (now && !now.retired_at && now.version.id !== sla.version.id) {
            overtakenNow = true
            await reload()
            return
          }
        }
        if (nameChanged) {
          await renameSla(sla.id, called)
          renamed = true
        }
        if (contentChanged) await editSla(sla.id, content)
      } catch (e) {
        // What is shown may be out of date: the SLA may have been retired, say.
        if (renamed || e instanceof Refused) await reload()
        throw e
      }
    }).then(async (ok) => {
      if (overtakenNow) return
      if (!ok) {
        if (renamed) {
          setTypedName(null)
          toast({ message: t('slaEditor.renamedOnly', { name: called }) })
        }
        return
      }
      onChanged()
      if (!sla) {
        leaving.current = true
        toast({ message: t('slaEditor.made', { name: called }) })
        replace(adminHref('sla'))
        return
      }
      toast({ message: t(contentChanged ? 'slaEditor.saved' : 'slaEditor.renamed', { name: called }) })
      // Save goes off with nothing left to save.
      focusFirstInput(form.current, from)
      await reload()
      forget()
    })
  }

  function addDay() {
    if (busy) return
    action.clear()
    const more = newDay ? withClosedDay(draft.closedDays, newDay) : null
    if (more) {
      edit({ closedDays: more })
      setNewDay('')
      setDayProblem(null)
    } else {
      setDayProblem(newDay
        ? t('slaEditor.dayTwice', { day: dayFormat(locale).format(new Date(newDay)) }) : t('slaEditor.dayMissing'))
    }
    dayField.current?.focus()
  }

  function removeDay(day: string, cross: Element) {
    const at = draft.closedDays.indexOf(day)
    edit({ closedDays: draft.closedDays.filter((other) => other !== day) })
    setDayProblem(null)
    // The cross goes with its pill: the keyboard goes on to the next one, or the one before.
    const others = [draft.closedDays[at + 1], draft.closedDays[at - 1]].filter((other) => other !== undefined)
    placeKeyboard(cross, ...others.map((other) => `${id}-remove-${other}`), `${id}-day`)
  }

  const sentenceId = (field: Field) => `${id}-${field}`
  /** What a field with something to put right is marked with; `hint` is what describes it anyway. */
  const marked = (field: Field, hint?: string) => ({
    'aria-invalid': problems[field] ? true : undefined,
    'aria-describedby': [problems[field] && sentenceId(field), hint].filter(Boolean).join(' ') || undefined,
  })
  const sentence = (field: Field) =>
    problems[field] && <p className="error" id={sentenceId(field)}>{problems[field]}</p>

  function hoursFields(label: string, field: Field, hours: Hours, change: (hours: Hours) => void) {
    return (
      <div className="sla-hours" role="group" aria-label={label}>
        {(['opens', 'closes'] as const).map((end) => (
          <label key={end}>
            {t(end === 'opens' ? 'slaEditor.from' : 'slaEditor.to')}
            <input type="time" value={hours[end]} {...marked(field)} onChange={(e) => change({ ...hours, [end]: e.target.value })} />
          </label>
        ))}
      </div>
    )
  }

  const toggleDay = (day: Weekday) => edit({
    days: week.filter((other) => (other === day) !== draft.days.includes(other)),
  })
  function toggleOwn(day: Weekday) {
    const { [day]: own, ...others } = draft.own
    edit({ own: own ? others : { ...draft.own, [day]: draft.hours } })
  }
  const covered = week.filter((day) => draft.days.includes(day))
  const long = (day: Weekday) => dayName(week.indexOf(day), locale)
  const toggles = (label: string, days: readonly Weekday[], pressed: (day: Weekday) => boolean, toggle: (day: Weekday) => void, hint?: string) => (
    <div className="sla-days" role="group" aria-label={label} aria-describedby={hint}>
      {days.map((day) => (
        <button key={day} type="button" className="pill" aria-pressed={pressed(day)} aria-label={long(day)} title={long(day)}
          onClick={() => toggle(day)}>
          {dayName(week.indexOf(day), locale, 'short')}
        </button>
      ))}
    </div>
  )

  const title = sla ? t('slaEditor.title', { name: sla.name }) : t(proposed ? 'slaEditor.firstTitle' : 'slaEditor.newTitle')
  return (
    <>
      <PageHead title={title} back={back} line={<>
        {sla?.is_default && <Tag tone="accent">{t('slas.default')}</Tag>}
        <span>{t(sla ? 'slaEditor.line' : proposed ? 'slaEditor.firstLine' : 'slaEditor.newLine')}</span>
      </>} actions={<>
        {sla ? (
          <button type="button" className="quiet" disabled={!changed || busy} onClick={(e) => {
            const from = e.currentTarget
            flushSync(forget)
            focusFirstInput(form.current, from)
          }}>{t('slaEditor.discard')}</button>
        ) : <button type="button" className="quiet" onClick={() => go(back.href)}>{t('action.cancel')}</button>}
        <WaitingButton type="submit" form={`${id}-form`} busy={busy} disabled={sla !== null && !changed}>{t('action.save')}</WaitingButton>
      </>} />
      {unreadable}
      {overtaken && <p className="warning" role="alert" ref={showWhole}>{t('slaEditor.overtaken')}</p>}
      {error !== null && !place && <div ref={showWhole}><Problem error={error} /></div>}
      {/* The sentences beside the fields say what the browser's own would. */}
      <form className="sla-editor" id={`${id}-form`} ref={form} noValidate onSubmit={save}>
        <div>
          <Card>
            <Row label={t('slaEditor.name')} htmlFor={`${id}-name`}>
              <input id={`${id}-name`} className="sla-name-field" value={name} maxLength={100} autoComplete="off" autoFocus={!sla}
                {...marked('name', `${id}-name-hint`)} onChange={(e) => editName(e.target.value)} />
              {sentence('name')}
              <p className="hint" id={`${id}-name-hint`}>{t('slaEditor.nameHint')}</p>
            </Row>
          </Card>
          <Card title={t('slaEditor.coverage')} line={t('slaEditor.coverageLine')}>
            <Row label={t('slaEditor.days')}>
              {toggles(t('slaEditor.days'), week, (day) => draft.days.includes(day), toggleDay)}
            </Row>
            <Row label={t('slaEditor.hours')}>
              {hoursFields(t('slaEditor.hours'), 'coverage', draft.hours, (hours) => edit({ hours }))}
              {sentence('coverage')}
              <Worth draft={draft} />
              <p className="hint">{t('slaEditor.midnightHint')}</p>
            </Row>
            {covered.length > 0 && (
              <Row label={t('slaEditor.ownDays')}>
                {toggles(t('slaEditor.ownDays'), covered, (day) => draft.own[day] !== undefined, toggleOwn, `${id}-own`)}
                {covered.map((day) => {
                  const own = draft.own[day]
                  return own && (
                    <div key={day} className="sla-own-day">
                      <span aria-hidden="true">{long(day)}</span>
                      {hoursFields(long(day), `coverage.${day}`, own, (hours) => edit({ own: { ...draft.own, [day]: hours } }))}
                      {sentence(`coverage.${day}`)}
                    </div>
                  )
                })}
                <p className="hint" id={`${id}-own`}>{t('slaEditor.ownDaysHint')}</p>
              </Row>
            )}
            <Row label={t('slaEditor.closedDays')}>
              <label className="sla-check">
                <input type="checkbox" checked={draft.nationalHolidaysClosed} aria-describedby={`${id}-holidays`}
                  onChange={(e) => edit({ nationalHolidaysClosed: e.target.checked })} />
                {t('slaEditor.holidays', { country: countryName(locale, settings.country) })}
              </label>
              <p className="hint" id={`${id}-holidays`}>{t('slaEditor.holidaysHint')}</p>
            </Row>
            <Row label={t('slaEditor.otherDays')}>
              {draft.closedDays.length > 0 && (
                <ul className="chips cross-pills" aria-label={t('slaEditor.otherDays')}>
                  {draft.closedDays.map((day) => {
                    const written = dayFormat(locale).format(new Date(day))
                    return (
                      <li key={day}>
                        <span>{written}</span>
                        <button type="button" id={`${id}-remove-${day}`} aria-label={t('slaEditor.removeDay', { day: written })}
                          title={t('slaEditor.removeDay', { day: written })} onClick={(e) => removeDay(day, e.currentTarget)}>
                          <span aria-hidden="true">×</span>
                        </button>
                      </li>
                    )
                  })}
                </ul>
              )}
              <div className="sla-new-day">
                {/* The years are those the core writes in four digits. */}
                <input id={`${id}-day`} type="date" min="0001-01-01" max="9999-12-31" ref={dayField} aria-label={t('slaEditor.newDay')}
                  value={newDay} {...marked('closed_days')} onChange={(e) => {
                    if (busy) return
                    action.clear()
                    setDayProblem(null)
                    setNewDay(e.target.value)
                  }} onKeyDown={(e) => {
                    // Enter adds the day rather than saving the SLA without it.
                    if (e.key !== 'Enter') return
                    e.preventDefault()
                    addDay()
                  }} />
                <button type="button" onClick={addDay}>{t('action.add')}</button>
              </div>
              {sentence('closed_days')}
            </Row>
          </Card>
          <Card title={t('slaEditor.times')} line={t('slaEditor.timesLine')}>
            <div className="sla-priorities">
              {/* The heads of the columns; in a narrow window each field says its own. */}
              <div className="sla-priority heads" aria-hidden="true">
                <span>{t('slaEditor.priority')}</span>
                <span>{t('slaEditor.firstResponse')}</span>
                <span>{t('slaEditor.solution')}</span>
                <span />
              </div>
              {priorities.map((priority) => {
                const named = t(`priority.${priority}`)
                return (
                  <div key={priority} className="sla-priority" role="group" aria-label={named}>
                    <strong>{named}</strong>
                    {timeKinds.map((kind) => (
                      <TimeFields key={kind} priority={named} kind={kind} time={draft.times[priority][kind]}
                        marks={marked(`times.${priority}.${kind}`)} onChange={(time) => editTime(priority, { [kind]: time })}>
                        {sentence(`times.${priority}.${kind}`)}
                      </TimeFields>
                    ))}
                    <label className="sla-check">
                      <input type="checkbox" checked={draft.times[priority].at_all_hours} aria-describedby={`${id}-times`}
                        onChange={(e) => editTime(priority, { at_all_hours: e.target.checked })} />
                      {t('slaEditor.atAllHours')}
                    </label>
                  </div>
                )
              })}
            </div>
            <p className="hint" id={`${id}-times`}>{t('slaEditor.timesHint')}</p>
            <p className="hint">{t('slaEditor.whoHasThem')}</p>
          </Card>
        </div>
        <WhenItStops />
      </form>
    </>
  )
}

/** A line of the form: what it is, and at its side the fields, or above them in a narrow window. */
function Row({ label, htmlFor, children }: { label: string; htmlFor?: string; children: ReactNode }) {
  return (
    <div className="sla-row">
      {/* A group of fields has a name of its own, which says the same. */}
      {htmlFor ? <label htmlFor={htmlFor}>{label}</label> : <span aria-hidden="true">{label}</span>}
      <div>{children}</div>
    </div>
  )
}

/** A time: its number, empty for no deadline, and its unit. */
function TimeFields({ priority, kind, time, marks, onChange, children }: {
  /** The priority's name. */
  priority: string
  kind: TimeKind
  time: TimeDraft
  marks: { 'aria-invalid': boolean | undefined; 'aria-describedby': string | undefined }
  onChange: (time: TimeDraft) => void
  /** What is to put right in it, if anything. */
  children: ReactNode
}) {
  const { t } = useI18n()
  const field = t(kind === 'solution' ? 'slaEditor.solution' : 'slaEditor.firstResponse')
  return (
    <div className="sla-time">
      <span className="sla-time-name" aria-hidden="true">{field}</span>
      {/* Not a number field, which would read what is no number as nothing, and so as no deadline. */}
      <input inputMode="numeric" autoComplete="off" value={time.amount} placeholder="–" aria-label={t('slaEditor.fieldOf', { priority, field })}
        {...marks} onChange={(e) => onChange({ ...time, amount: e.target.value })} />
      <select value={time.unit} aria-label={t('slaEditor.unitOf', { priority, field })}
        onChange={(e) => onChange({ ...time, unit: timeUnits.find((unit) => unit === e.target.value) ?? time.unit })}>
        {timeUnits.map((unit) => <option key={unit} value={unit}>{t(`slaEditor.unit.${unit}`)}</option>)}
      </select>
      {children}
    </div>
  )
}
