// The add-ons the help desk has registered: switching them on and off, changing the URL the core
// reaches them at, how delivering events to them goes, and their order for live details.
// Registering one, and issuing it a new token, stay on the server's command line, where its
// secrets are made.
import { useId, useState, type FormEvent, type ReactNode } from 'react'
import { addonName, inLanguage } from './addon'
import {
  listAddons, liveDetailsOrder, setAddonEnabled, setAddonUrl, setLiveDetailsOrder, type AddonState,
  type ConflictList, type NameListState, type OrderedAddon,
} from './api/client'
import { useI18n } from './i18n/context'
import { Problem } from './Problem'
import { useAction, useLoad, type Action, type Loaded } from './useAction'

const loadAddons = () => listAddons()
const loadOrder = () => liveDetailsOrder()

export function AdminAddons({ onSignedOut }: { onSignedOut: () => void }) {
  const { t, rich } = useI18n()
  const addons = useLoad(loadAddons, onSignedOut)
  const order = useLoad(loadOrder, onSignedOut)
  const action = useAction(onSignedOut)
  // Its own, so that a refusal of the order shows beside the order.
  const ordering = useAction(onSignedOut)
  // The add-on whose URL is being changed, with what is typed for it.
  const [editing, setEditing] = useState<{ name: string; url: string } | null>(null)
  const id = useId()

  function toggle(a: AddonState) {
    void action.run(() => setAddonEnabled(a.name, !a.enabled)).then(() => addons.reload())
  }

  function saveUrl(event: FormEvent) {
    event.preventDefault()
    if (!editing || !editing.url.trim()) return
    void action.run(() => setAddonUrl(editing.name, editing.url.trim())).then(async (ok) => {
      if (!ok) return
      setEditing(null)
      await addons.reload()
    })
  }

  const list = (items: string[]) => (items.length ? items.join(', ') : <span className="muted">—</span>)
  return (
    <>
      <section className="panel" aria-labelledby={`${id}-title`}>
        <div className="title-row">
          <h2 id={`${id}-title`}>{t('addons.title')}</h2>
          <button type="button" className="link" disabled={action.busy || ordering.busy}
            onClick={() => void Promise.all([addons.reload(), order.reload()])}>
            {t('admin.refresh')}
          </button>
        </div>
        <Problem error={addons.error} />
        {addons.data?.length === 0 && <p className="empty">{t('addons.empty')}</p>}
        {addons.data && addons.data.length > 0 && (
          <table className="data">
            <thead>
              <tr>
                <th>{t('addons.name')}</th><th>{t('addons.events')}</th><th>{t('addons.scopes')}</th>
                <th className="figure">{t('addons.pending')}</th><th className="figure">{t('addons.failing')}</th>
                <th>{t('addons.switch')}</th>
              </tr>
            </thead>
            <tbody>
              {addons.data.map((a) => (
                <AddonRows key={a.name} addon={a} busy={action.busy} list={list} onToggle={() => toggle(a)}
                  url={editing?.name === a.name ? editing.url : null}
                  onEdit={() => setEditing({ name: a.name, url: a.url })}
                  onUrlChange={(url) => setEditing({ name: a.name, url })}
                  onSave={saveUrl}
                  onCancel={() => { setEditing(null); action.clear() }} />
              ))}
            </tbody>
          </table>
        )}
        <Problem error={action.error} />
      </section>
      <p className="hint">{rich('addons.register', { code: (inner) => <code>{inner}</code> })}</p>
      <LiveDetailsOrder order={order} action={ordering}
        switchedOff={new Set(addons.data?.filter((a) => !a.enabled).map((a) => a.name))} />
    </>
  )
}

/**
 * The order in which add-ons speak for a standard measure of live details, each add-on moved one
 * place up or down at a time; shown once there are two add-ons to order, or when it cannot be
 * read. A switched-off add-on keeps its place and says so. The buttons stay focusable at the ends
 * of the list and while a move is saved, so that the keyboard stays on the add-on just moved.
 */
function LiveDetailsOrder({ order, action, switchedOff }: {
  order: Loaded<OrderedAddon[]>
  action: Action
  /** The add-ons switched off, by name. */
  switchedOff: ReadonlySet<string>
}) {
  const { t } = useI18n()
  const id = useId()
  const addons = order.data
  if (!order.error && (!addons || addons.length < 2)) return null

  function move(from: number, to: number) {
    if (!addons || action.busy || to < 0 || to >= addons.length) return
    const moved = addons.map((a) => a.name)
    ;[moved[from], moved[to]] = [moved[to], moved[from]]
    // Busy until the order is read again, after a refusal too: a move made before would swap from
    // the list as it was and undo this one.
    void action.run(async () => {
      try {
        await setLiveDetailsOrder(moved)
      } finally {
        await order.reload()
      }
    })
  }

  return (
    <section className="panel" aria-labelledby={`${id}-title`}>
      <h2 id={`${id}-title`}>{t('addons.order.title')}</h2>
      <Problem error={order.error} />
      {addons && addons.length >= 2 && (
        <>
          <p className="hint">{t('addons.order.hint')}</p>
          <ol className="addon-order">
            {addons.map(({ name, displayName }, i) => {
              const shown = addonName(name, displayName)
              const up = t('addons.order.up', { name: shown })
              const down = t('addons.order.down', { name: shown })
              return (
                <li key={name}>
                  <span className="addon-order-name">
                    {shown}
                    {switchedOff.has(name) && <span className="muted"> ({t('addons.order.off')})</span>}
                  </span>
                  <button type="button" className={i === 0 ? 'end' : undefined}
                    aria-disabled={action.busy || i === 0} aria-label={up} title={up}
                    onClick={() => move(i, i - 1)}>
                    <Arrow pointing="up" />
                  </button>
                  <button type="button" className={i === addons.length - 1 ? 'end' : undefined}
                    aria-disabled={action.busy || i === addons.length - 1} aria-label={down} title={down}
                    onClick={() => move(i, i + 1)}>
                    <Arrow pointing="down" />
                  </button>
                </li>
              )
            })}
          </ol>
        </>
      )}
      <Problem error={action.error} />
    </section>
  )
}

/** An arrow up or down in the text's colour, for the buttons that move an add-on. */
function Arrow({ pointing }: { pointing: 'up' | 'down' }) {
  return (
    <svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true" focusable="false" fill="none"
      stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
      <path d={pointing === 'up' ? 'M8 13V3M3.5 7.5 8 3l4.5 4.5' : 'M8 3v10M3.5 8.5 8 13l4.5-4.5'} />
    </svg>
  )
}

/**
 * An add-on's row, with its URL or, while it is being changed, the form that changes it, and below
 * it why its latest delivery failed, if one did.
 */
function AddonRows({ addon: a, busy, list, onToggle, url, onEdit, onUrlChange, onSave, onCancel }: {
  addon: AddonState
  busy: boolean
  list: (items: string[]) => ReactNode
  onToggle: () => void
  /** What is typed for the add-on's URL while it is being changed, else null. */
  url: string | null
  onEdit: () => void
  onUrlChange: (url: string) => void
  onSave: (event: FormEvent) => void
  onCancel: () => void
}) {
  const { t, formatNumber } = useI18n()
  const shown = addonName(a.name, a.display_name)
  return (
    <>
      <tr className={a.enabled ? '' : 'retired'}>
        <td>
          <strong>{shown}</strong>
          {/* The name commands and configuration know it by, when it reads otherwise. */}
          {shown.toLowerCase() !== a.name && <> <code className="muted small">{a.name}</code></>}
          {url === null ? (
            <div className="muted small">
              {a.url}{' '}
              <button type="button" className="link" disabled={busy} onClick={onEdit}>
                {t('addons.changeUrl')}
              </button>
            </div>
          ) : (
            <form className="inline-form" onSubmit={onSave}>
              <input type="url" required value={url} aria-label={t('addons.urlNamed', { name: shown })}
                onChange={(e) => onUrlChange(e.target.value)} />
              <button type="submit" disabled={busy || !url.trim()}>{t('action.save')}</button>
              <button type="button" className="quiet" disabled={busy} onClick={onCancel}>{t('action.cancel')}</button>
              <p className="muted small">{t('addons.urlHint')}</p>
            </form>
          )}
        </td>
        <td className="wrap">{list(a.events)}</td>
        <td className="wrap">{list(a.scopes)}</td>
        <td className="figure">{formatNumber(a.pending)}</td>
        <td className={`figure ${a.failing > 0 ? 'error' : ''}`}>{formatNumber(a.failing)}</td>
        <td>
          <label className="switch">
            <input type="checkbox" role="switch" checked={a.enabled} disabled={busy} onChange={onToggle}
              aria-label={t('addons.switchNamed', { name: shown })} />
            <span>{a.enabled ? t('addons.on') : t('addons.off')}</span>
          </label>
        </td>
      </tr>
      {a.last_error && (
        <tr className="addon-error">
          <td colSpan={6}>
            <p className="error">{t('addons.lastError', { error: a.last_error })}</p>
          </td>
        </tr>
      )}
      {(a.names || a.conflicts) && (
        <tr className="addon-state">
          <td colSpan={6}>
            {a.names && <UncoveredNames names={a.names} />}
            {a.conflicts && <Conflicts list={a.conflicts} />}
          </td>
        </tr>
      )}
    </>
  )
}

/**
 * The names of the add-on's latest name list that no external reference covers, each below the
 * name it is nested in: agents still have to give them a customer.
 */
function UncoveredNames({ names }: { names: NameListState }) {
  const { t, formatTime } = useI18n()
  const time = formatTime(names.updated_at)
  if (names.uncovered.length === 0) {
    return <p className="muted small">{t('addons.allCovered', { system: names.system, time })}</p>
  }
  return (
    <details className="addon-state-list">
      <summary>{t('addons.uncovered', { count: names.uncovered.length, system: names.system, time })}</summary>
      <p className="muted small">{t('addons.uncoveredHint')}</p>
      <ul className="uncovered-names">
        {names.uncovered.map((n) => (
          <li key={n.name} style={{ paddingInlineStart: `${n.depth}rem` }}>{n.name}</li>
        ))}
      </ul>
    </details>
  )
}

/** The conflicts the add-on last reported, each in the agent's language as the add-on wrote it. */
function Conflicts({ list }: { list: ConflictList }) {
  const { t, locale, formatTime } = useI18n()
  const time = formatTime(list.updated_at)
  if (list.conflicts.length === 0) return <p className="muted small">{t('addons.noConflicts', { time })}</p>
  return (
    <details className="addon-state-list" open>
      <summary className="has-conflicts">{t('addons.conflicts', { count: list.conflicts.length, time })}</summary>
      <p className="muted small">{t('addons.conflictsHint')}</p>
      <ul className="conflicts">
        {list.conflicts.map((c, i) => (
          <li key={i}>{inLanguage(c.sentence, locale)}</li>
        ))}
      </ul>
    </details>
  )
}
