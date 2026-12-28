// The asset kinds the help desk manages: each says whether its assets move with their holder or
// stay at their site, and has the icon drawn beside its assets' names. They are part of the
// catalog, changed by those who manage it.
import { Fragment, useId, useRef, useState, type FormEvent } from 'react'
import { createAssetKind, listAssetKinds, updateAssetKind, type AssetKindIcon } from './api/client'
import { Card } from './Card'
import { useI18n } from './i18n/context'
import { KindIcon } from './KindIcon'
import { Problem } from './Problem'
import { RowProblem } from './RowProblem'
import { useAction, useLoad } from './useAction'
import { focusFirstInput, useKeyboardPlace } from './useKeyboardPlace'
import { WaitingButton } from './WaitingButton'

const loadKinds = () => listAssetKinds()

/** Whether a kind's assets move with their holder, as a select's value. */
const movesValue = (movesWithHolder: boolean) => (movesWithHolder ? 'holder' : 'site')

/**
 * The icons to choose from, in the order the select lists them, generic last as the one for any
 * other kind. Written as the set of every icon, so that one the core adds fails type-checking here
 * until it is listed, and one listed twice or unknown does too.
 */
const icons = Object.keys({
  workstation: true, laptop: true, server: true, firewall: true, switch: true,
  access_point: true, nas: true, printer: true, phone: true, application: true, licence: true,
  generic: true,
} satisfies Record<AssetKindIcon, true>) as AssetKindIcon[]

/** What is typed and picked for a kind, new or being edited. */
interface Draft {
  name: string
  movesWithHolder: boolean
  icon: AssetKindIcon
}

const blank: Draft = { name: '', movesWithHolder: false, icon: 'generic' }

/**
 * The select of a kind's icon, with the icon it would draw beside it, since a select's options
 * show words only. The drawing is left out for screen readers, which read the icon chosen in the
 * select; inside the form's label, it would otherwise join the label's words.
 */
function IconChoice({ value, kindName, onChange, ...field }: {
  value: AssetKindIcon
  kindName: string
  onChange: (icon: AssetKindIcon) => void
  form?: string
  'aria-label'?: string
}) {
  const { t } = useI18n()
  return (
    <span className="icon-choice">
      <select {...field} value={value} onChange={(e) => onChange(e.target.value as AssetKindIcon)}>
        {icons.map((icon) => <option key={icon} value={icon}>{t(`kindIcon.${icon}`)}</option>)}
      </select>
      <span aria-hidden="true">
        <KindIcon icon={value} name={kindName.trim() || t(`kindIcon.${value}`)} />
      </span>
    </span>
  )
}

export function AdminKinds({ onSignedOut }: { onSignedOut: () => void }) {
  const { t } = useI18n()
  const kinds = useLoad(loadKinds, onSignedOut)
  // Each keeps its own refusal, shown under the form or the row that asked.
  const creating = useAction(onSignedOut)
  const saving = useAction(onSignedOut)
  const busy = creating.busy || saving.busy
  // The kind being edited, with what is typed and picked for it.
  const [editing, setEditing] = useState<(Draft & { id: string }) | null>(null)
  // The kind last saved: its refusal shows under its row, also when that comes after Cancel.
  const [saved, setSaved] = useState<string | null>(null)
  // What is typed and picked for a new kind; null while its form is closed.
  const [adding, setAdding] = useState<Draft | null>(null)
  const addButton = useRef<HTMLButtonElement>(null)
  const placeKeyboard = useKeyboardPlace()
  const id = useId()

  function closeAdding() {
    setAdding(null)
    creating.clear()
    addButton.current?.focus()
  }

  function add(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    const form = event.currentTarget
    const from = document.activeElement
    if (!adding?.name.trim()) return
    void creating.run(() => createAssetKind(adding.name.trim(), adding.movesWithHolder, adding.icon))
      .then(async (ok) => {
        if (!ok) return
        // The form stays open, so that several kinds are added one after the other.
        setAdding(blank)
        focusFirstInput(form, from)
        await kinds.reload()
      })
  }

  function closeEditing(kindId: string, from: Element) {
    setEditing(null)
    saving.clear()
    placeKeyboard(from, `${id}-edit-${kindId}`)
  }

  function save(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    const form = event.currentTarget
    if (!editing || !editing.name.trim()) return
    setSaved(editing.id)
    void saving.run(() => updateAssetKind(editing.id, editing.name.trim(), editing.movesWithHolder, editing.icon))
      .then(async (ok) => {
        if (!ok) return
        closeEditing(editing.id, form)
        await kinds.reload()
      })
  }

  const where = (moves: boolean) => (moves ? t('kinds.movesWithHolder') : t('kinds.staysAtSite'))
  const whereOptions = [false, true].map((moves) => (
    <option key={movesValue(moves)} value={movesValue(moves)}>{where(moves)}</option>
  ))
  return (
    <Card title={t('kinds.title')} line={t('kinds.hint')} actions={
      <WaitingButton ref={addButton} className="primary" aria-expanded={adding !== null} busy={busy}
        onClick={() => (adding ? closeAdding() : setAdding(blank))}>
        {t('kinds.add')}
      </WaitingButton>
    }>
      {adding && (
        <form className="inline-form" aria-label={t('kinds.add')} onSubmit={add}>
          <label>
            {t('kinds.name')}
            <input required autoFocus value={adding.name} placeholder={t('kinds.namePlaceholder')}
              onChange={(e) => setAdding({ ...adding, name: e.target.value })} />
          </label>
          <label>
            {t('kinds.placement')}
            <select value={movesValue(adding.movesWithHolder)}
              onChange={(e) => setAdding({ ...adding, movesWithHolder: e.target.value === movesValue(true) })}>
              {whereOptions}
            </select>
          </label>
          <label>
            {t('kinds.icon')}
            <IconChoice value={adding.icon} kindName={adding.name}
              onChange={(icon) => setAdding({ ...adding, icon })} />
          </label>
          <span className="row-actions">
            <WaitingButton type="submit" disabled={!adding.name.trim()} busy={busy}>{t('action.add')}</WaitingButton>
            <WaitingButton className="quiet" busy={busy} onClick={closeAdding}>{t('action.close')}</WaitingButton>
          </span>
        </form>
      )}
      <Problem error={creating.error} />
      <Problem error={kinds.error} />
      {kinds.data?.length === 0 && <p className="empty">{t('kinds.empty', { action: t('kinds.add') })}</p>}
      {kinds.data && kinds.data.length > 0 && (
        // The row being edited submits the form below by its id, so that the table sits in no form.
        <div className="table-scroll">
          <table className="data kinds">
            <thead>
              <tr>
                <th>{t('kinds.name')}</th><th>{t('kinds.placement')}</th><th>{t('kinds.icon')}</th>
                <th><span className="visually-hidden">{t('table.actions')}</span></th>
              </tr>
            </thead>
            <tbody>
              {kinds.data.map((k) => editing?.id === k.id ? (
                // Its own key: reusing the shown row would turn the clicked Edit button into Save,
                // and the click would then submit the form.
                <Fragment key={`${k.id}-edit`}>
                  <tr>
                    <td>
                      <input form={`${id}-edit`} aria-label={t('kinds.name')} required autoFocus value={editing.name}
                        onChange={(e) => setEditing({ ...editing, name: e.target.value })} />
                    </td>
                    <td>
                      <select form={`${id}-edit`} aria-label={t('kinds.placement')} value={movesValue(editing.movesWithHolder)}
                        onChange={(e) => setEditing({ ...editing, movesWithHolder: e.target.value === movesValue(true) })}>
                        {whereOptions}
                      </select>
                    </td>
                    <td>
                      <IconChoice form={`${id}-edit`} aria-label={t('kinds.icon')} value={editing.icon}
                        kindName={editing.name} onChange={(icon) => setEditing({ ...editing, icon })} />
                    </td>
                    <td className="row-actions">
                      <WaitingButton type="submit" form={`${id}-edit`} disabled={!editing.name.trim()} busy={busy}>
                        {t('action.save')}
                      </WaitingButton>
                      <button type="button" className="quiet" onClick={(e) => closeEditing(k.id, e.currentTarget)}>
                        {t('action.cancel')}
                      </button>
                    </td>
                  </tr>
                  <RowProblem error={saved === k.id ? saving.error : null} columns={4} />
                </Fragment>
              ) : (
                <Fragment key={k.id}>
                  <tr>
                    <td><strong>{k.name}</strong></td>
                    <td>{where(k.moves_with_holder)}</td>
                    <td>
                      {/* The icon's name beside it says what it draws: the drawing itself is left out
                          for screen readers, which would read the kind's name again. */}
                      <span className="icon-named">
                        <span aria-hidden="true"><KindIcon icon={k.icon} name={k.name} /></span>
                        {t(`kindIcon.${k.icon}`)}
                      </span>
                    </td>
                    <td className="row-actions">
                      <WaitingButton id={`${id}-edit-${k.id}`} className="link" busy={busy}
                        onClick={() => {
                          saving.clear()
                          setEditing({ id: k.id, name: k.name, movesWithHolder: k.moves_with_holder, icon: k.icon })
                        }}>
                        {t('action.edit')}
                      </WaitingButton>
                    </td>
                  </tr>
                  <RowProblem error={saved === k.id ? saving.error : null} columns={4} />
                </Fragment>
              ))}
            </tbody>
          </table>
        </div>
      )}
      {editing && <form id={`${id}-edit`} onSubmit={save} />}
    </Card>
  )
}
