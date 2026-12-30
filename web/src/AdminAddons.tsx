// The add-ons the help desk has registered: switching them on and off, changing the URL the core
// reaches them at, how delivering events to them goes, and their order for live details.
// Registering one, and issuing it a new token, stay on the server's command line, where its
// secrets are made.
import { useId, useState, type CSSProperties, type FormEvent, type MouseEvent, type ReactNode } from 'react'
import { addonName, inLanguage } from './addon'
import {
  listAddons, liveDetailsOrder, setAddonEnabled, setAddonUrl, setLiveDetailsOrder, type AddonState,
  type ConflictList, type NameListState, type OrderedAddon,
} from './api/client'
import { Card } from './Card'
import { deployHref } from './docs'
import { useI18n } from './i18n/context'
import { Problem } from './Problem'
import { RowProblem } from './RowProblem'
import { useAction, useLoad, type Action, type Loaded } from './useAction'
import { useKeyboardPlace } from './useKeyboardPlace'
import { WaitingButton } from './WaitingButton'

const loadAddons = () => listAddons()
const loadOrder = () => liveDetailsOrder()

export function AdminAddons({ onSignedOut }: { onSignedOut: () => void }) {
  const { t, rich } = useI18n()
  const addons = useLoad(loadAddons, onSignedOut)
  const order = useLoad(loadOrder, onSignedOut)
  // One for the whole table, so that one change runs at a time.
  const action = useAction(onSignedOut)
  // The add-on the last change was about, which shows its refusal, and whether it was its switch.
  const [changed, setChanged] = useState<{ name: string; bySwitch: boolean } | null>(null)
  // Its own, so that a refusal of the order shows beside the order.
  const ordering = useAction(onSignedOut)
  const busy = action.busy || ordering.busy
  // The add-on whose URL is being changed, with what is typed for it.
  const [editing, setEditing] = useState<{ name: string; url: string } | null>(null)
  const placeKeyboard = useKeyboardPlace()
  const id = useId()
  const changeUrlId = (name: string) => `${id}-url-${name}`

  function toggle(a: AddonState) {
    // Not by disabling the switch, which would lose the keyboard's place.
    if (action.busy) return
    setChanged({ name: a.name, bySwitch: true })
    // Busy until the add-ons are read again, after a refusal too: the switch then says what is so.
    void action.run(async () => {
      try {
        await setAddonEnabled(a.name, !a.enabled)
      } finally {
        await addons.reload()
      }
    })
  }

  function closeUrl(name: string, from: Element) {
    setEditing(null)
    action.clear()
    placeKeyboard(from, changeUrlId(name))
  }

  function saveUrl(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    const form = event.currentTarget
    if (!editing || !editing.url.trim()) return
    setChanged({ name: editing.name, bySwitch: false })
    void action.run(() => setAddonUrl(editing.name, editing.url.trim())).then(async (ok) => {
      if (!ok) return
      closeUrl(editing.name, form)
      await addons.reload()
    })
  }

  const list = (items: string[]) => (items.length ? items.join(', ') : <span className="muted">—</span>)
  return (
    <>
      <Card title={t('addons.title')} actions={
        <WaitingButton className="link" busy={busy}
          onClick={() => void Promise.all([addons.reload(), order.reload()])}>
          {t('admin.refresh')}
        </WaitingButton>
      }>
        <Problem error={addons.error} />
        {addons.data?.length === 0 && <p className="empty">{t('addons.empty')}</p>}
        {addons.data && addons.data.length > 0 && (
          <div className="table-scroll">
            <table className="data addons">
              <thead>
                <tr>
                  <th>{t('addons.name')}</th><th>{t('addons.events')}</th><th>{t('addons.scopes')}</th>
                  <th className="figure">{t('addons.pending')}</th><th className="figure">{t('addons.failing')}</th>
                  <th>{t('addons.switch')}</th>
                </tr>
              </thead>
              <tbody>
                {addons.data.map((a) => (
                  <AddonRows key={a.name} addon={a} busy={action.busy}
                    switching={action.busy && changed?.name === a.name && changed.bySwitch}
                    refusal={changed?.name === a.name ? action.error : null} list={list} onToggle={() => toggle(a)}
                    url={{
                      typed: editing?.name === a.name ? editing.url : null,
                      changeId: changeUrlId(a.name),
                      onOpen: () => {
                        action.clear()
                        setEditing({ name: a.name, url: a.url })
                      },
                      onType: (url) => setEditing({ name: a.name, url }),
                      onSave: saveUrl,
                      onCancel: (e) => closeUrl(a.name, e.currentTarget),
                    }} />
                ))}
              </tbody>
            </table>
          </div>
        )}
        <p className="hint">
          {rich('addons.register', {
            code: (inner) => <code>{inner}</code>,
            link: (inner) => <a href={deployHref} target="_blank" rel="noopener noreferrer">{inner}</a>,
          })}
        </p>
      </Card>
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
    <Card title={t('addons.order.title')} line={addons && addons.length >= 2 ? t('addons.order.hint') : undefined}>
      <Problem error={order.error} />
      {addons && addons.length >= 2 && (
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
      )}
      <Problem error={action.error} />
    </Card>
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

/** An add-on's URL in its row: the form that changes it, and what opens and closes it. */
interface UrlChange {
  /** What is typed for it while it is being changed, else null. */
  typed: string | null
  /** The id of the button that opens the form. */
  changeId: string
  onOpen: () => void
  onType: (url: string) => void
  onSave: (event: FormEvent<HTMLFormElement>) => void
  onCancel: (event: MouseEvent<HTMLButtonElement>) => void
}

/**
 * An add-on's row, with its URL or, while it is being changed, the form that changes it, and below
 * it why its last change was refused, if it was, and why its latest delivery failed, if one did.
 */
function AddonRows({ addon: a, busy, switching, refusal, list, onToggle, url }: {
  addon: AddonState
  /** Whether a change to any add-on is under way. */
  busy: boolean
  /** Whether this add-on is being switched on or off. */
  switching: boolean
  /** Why the last change to this add-on was refused, else null. */
  refusal: unknown
  list: (items: string[]) => ReactNode
  onToggle: () => void
  url: UrlChange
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
          {url.typed === null ? (
            <div className="muted small">
              <code>{a.url}</code>{' '}
              <WaitingButton id={url.changeId} className="link" busy={busy} onClick={url.onOpen}>
                {t('addons.changeUrl')}
              </WaitingButton>
            </div>
          ) : (
            <form className="inline-form" onSubmit={url.onSave}>
              <input type="url" required autoFocus value={url.typed} aria-label={t('addons.urlNamed', { name: shown })}
                onChange={(e) => url.onType(e.target.value)} />
              <WaitingButton type="submit" disabled={!url.typed.trim()} busy={busy}>{t('action.save')}</WaitingButton>
              <WaitingButton className="quiet" busy={busy} onClick={url.onCancel}>{t('action.cancel')}</WaitingButton>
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
            <input type="checkbox" role="switch" checked={a.enabled} onChange={onToggle}
              aria-disabled={busy || undefined} aria-busy={switching || undefined}
              aria-label={t('addons.switchNamed', { name: shown })} />
            <span>{a.enabled ? t('addons.on') : t('addons.off')}</span>
          </label>
        </td>
      </tr>
      <RowProblem error={refusal} columns={6} />
      {a.last_error && (
        <tr className="row-error">
          <td colSpan={6}>
            <div><p className="error">{t('addons.lastError', { error: a.last_error })}</p></div>
          </td>
        </tr>
      )}
      {(a.names || a.conflicts) && (
        <tr className="addon-state">
          <td colSpan={6}>
            <div>
              {a.names && <UncoveredNames names={a.names} />}
              {a.conflicts && <Conflicts list={a.conflicts} />}
            </div>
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
          <li key={n.name} style={{ '--depth': n.depth } as CSSProperties}>{n.name}</li>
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
