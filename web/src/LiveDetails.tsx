// The typed values of an add-on's live details (ADR 0018), as the asset's page draws them in the
// add-on's panel: its open problems, then its measures, times and text fields, each as a label and
// a value. A state is always a shape beside its colour, and its word for screen readers.
import type { DetailField, DetailMeasure, DetailState, LiveDetails } from './api/client'
import { inLanguage } from './addon'
import { useI18n } from './i18n/context'
import { Instant } from './Instant'
import { agedLike, isStale, panelAge, readMeasure, relativeTime } from './liveFormat'

/** A state's shape in its colour, as the asset state's: ok a dot, warning a triangle, problem a diamond. */
export function StateShape({ state }: { state: DetailState }) {
  const { t } = useI18n()
  return (
    <span className={`asset-state state-shape state-${state}`}>
      <span className="visually-hidden">{t(`liveDetails.${state}`)}</span>
    </span>
  )
}

/** An instant as how long ago it is, its exact date and time when pressed (Instant). */
export function When({ at, now }: { at: string; now: number }) {
  const { locale } = useI18n()
  return <Instant at={at}>{relativeTime(at, now, locale)}</Instant>
}

/** The age the panel says once for its values, as panelAge finds it; null when each says its own. */
type Shared = { shown: string } | null

/**
 * "updated 3 hours ago" beside a value read more than 15 minutes ago, nothing beside one read since;
 * when the panel says its values' age once (`shared`), only beside a value whose age, as shown,
 * differs, one read since then included ("updated now").
 */
function Updated({ asOf, shared, now }: { asOf: string | null | undefined; shared: Shared; now: number }) {
  const { rich, locale } = useI18n()
  if (shared ? agedLike(asOf, shared.shown, now, locale) : !isStale(asOf, now)) return null
  const at = asOf ?? new Date(now).toISOString()
  // The space keeps it a word apart from the value for screen readers and copied text.
  return <> <span className="muted updated">{rich('liveDetails.updated', { when: <When at={at} now={now} /> })}</span></>
}

/** How many problems are named where live details show outside the asset's page. */
const namedElsewhere = 3

/**
 * The asset's open problems in the add-on's system, worst first as it orders them: each its state's
 * shape and its name (a link to it when the add-on gives one); then how many more are open when
 * not all are listed. On the asset's page every problem the add-on lists, with its severity in the
 * add-on's words, in the agent's language as a label is, and since when, counted from `now`;
 * elsewhere, `brief`, the first three by name alone, as their times would not be kept current there.
 */
export function LiveProblems(props: { details: LiveDetails } & ({ brief?: false; now: number } | { brief: true })) {
  const { t, rich, locale } = useI18n()
  const problems = props.details.problems ?? []
  if (problems.length === 0) return null
  const shown = props.brief ? problems.slice(0, namedElsewhere) : problems
  // The add-on gives a total only when it lists fewer than are open.
  const more = Math.max(props.details.problems_total ?? 0, problems.length) - shown.length
  return (
    <div className="live-problems">
      <ul aria-label={t('liveDetails.problems')}>
        {shown.map((p, i) => {
          const severity = !props.brief && p.severity ? inLanguage(p.severity, locale) : null
          return (
            <li key={i}>
              <StateShape state={p.state} />
              {/* The rest wraps beside the shape, so that the shape stays beside the name. */}
              <span className="problem-line">
                <span className="problem-name">
                  {p.url ? <a href={p.url} target="_blank" rel="noopener noreferrer">{p.name}</a> : p.name}
                </span>
                {severity && <span className="muted">{severity}</span>}
                {!props.brief && p.since && (
                  <span className="muted">{rich('liveDetails.started', { when: <When at={p.since} now={props.now} /> })}</span>
                )}
              </span>
            </li>
          )
        })}
      </ul>
      {more > 0 && <p className="muted">{t('liveDetails.moreProblems', { count: more })}</p>}
    </div>
  )
}

/**
 * The add-on's measures, times and text fields, in that order, each a label and its value. With
 * `typed` false, as on a ticket, only the text fields as text; an answer with only text fields
 * reads the same either way, unless a field has a state or was read long ago. When most of them
 * were read long ago at the same time, as shown, "updated" says it once above them, and beside a
 * value only when its age differs.
 */
export function LiveValues({ details, typed, now }: { details: LiveDetails; typed: boolean; now: number }) {
  const { locale, rich } = useI18n()
  const measures = typed ? (details.measures ?? []) : []
  const times = typed ? (details.times ?? []) : []
  if (measures.length + times.length + details.fields.length === 0) return null
  const shared = typed
    ? panelAge([...measures, ...times, ...details.fields].map((v) => v.as_of), now, locale)
    : null
  return (
    <>
      {shared && (
        <p className="muted values-updated">
          {rich('liveDetails.valuesUpdated', { when: <When at={shared.at} now={now} /> })}
        </p>
      )}
      <dl className="label-values">
        {measures.map((m, i) => (
          <div key={`m${i}`}>
            <dt>{inLanguage(m.label, locale)}</dt>
            <dd><Measure measure={m} shared={shared} now={now} /></dd>
          </div>
        ))}
        {times.map((time, i) => (
          <div key={`t${i}`}>
            <dt>{inLanguage(time.label, locale)}</dt>
            <dd><When at={time.at} now={now} /><Updated asOf={time.as_of} shared={shared} now={now} /></dd>
          </div>
        ))}
        {details.fields.map((f, i) => <Field key={i} field={f} typed={typed} shared={shared} now={now} />)}
      </dl>
    </>
  )
}

/**
 * A measure: a bar with its value and maximum when it has one, a plain number with its unit
 * otherwise; coloured by its state, with the state's shape beside its value, on the same line at
 * every width.
 */
function Measure({ measure: m, shared, now }: { measure: DetailMeasure; shared: Shared; now: number }) {
  const { t, locale } = useI18n()
  const reading = readMeasure(m, locale)
  return (
    <span className={`measure${m.state ? ` state-${m.state}` : ''}`}>
      {/* The bar only draws what its text says. */}
      {reading.fill !== null && (
        <span className="measure-bar" aria-hidden="true">
          <span style={{ inlineSize: `${reading.fill * 100}%` }} />
        </span>
      )}
      <span className="measure-reading">
        {m.state && <StateShape state={m.state} />}
        <span className="measure-value">
          {reading.max ? t('liveDetails.ofMax', { value: reading.value, max: reading.max }) : reading.value}
        </span>
      </span>
      {reading.share && <span className="muted">{reading.share}</span>}
      <Updated asOf={m.as_of} shared={shared} now={now} />
    </span>
  )
}

/**
 * A text field, its label and value in the agent's language, else in English. On the asset's page a
 * field with a state has its label and value in the state's colour, the shape before the value,
 * without changing the asset state; and one read long ago says when.
 */
function Field({ field: f, typed, shared, now }: { field: DetailField; typed: boolean; shared: Shared; now: number }) {
  const { locale } = useI18n()
  const state = typed ? f.state : null
  return (
    <div>
      <dt className={state ? `field-state state-${state}` : undefined}>{inLanguage(f.label, locale)}</dt>
      <dd className={state ? `field-state state-${state}` : undefined}>
        {state && <StateShape state={state} />}
        {inLanguage(f.value, locale)}
        {typed && <Updated asOf={f.as_of} shared={shared} now={now} />}
      </dd>
    </div>
  )
}
