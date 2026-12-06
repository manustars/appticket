// The asset kinds the help desk manages: each says whether its assets move with their holder or
// stay at their site, and has the icon drawn beside its assets' names. They are part of the
// catalog, changed by those who manage it.
import { useId, useState, type FormEvent } from 'react'
import { createAssetKind, listAssetKinds, updateAssetKind, type AssetKindIcon } from './api/client'
import { useI18n } from './i18n/context'
import { KindIcon } from './KindIcon'
import { Problem } from './Problem'
import { useAction, useLoad } from './useAction'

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
  const action = useAction(onSignedOut)
  // The kind being edited, with what is typed and picked for it.
  const [editing, setEditing] = useState<(Draft & { id: string }) | null>(null)
  const [adding, setAdding] = useState<Draft>(blank)
  const id = useId()

  function add(event: FormEvent) {
    event.preventDefault()
    if (!adding.name.trim()) return
    void action.run(() => createAssetKind(adding.name.trim(), adding.movesWithHolder, adding.icon))
      .then(async (ok) => {
        if (!ok) return
        setAdding(blank)
        await kinds.reload()
      })
  }

  function save(event: FormEvent) {
    event.preventDefault()
    if (!editing || !editing.name.trim()) return
    void action.run(() => updateAssetKind(editing.id, editing.name.trim(), editing.movesWithHolder, editing.icon))
      .then(async (ok) => {
        if (!ok) return
        setEditing(null)
        await kinds.reload()
      })
  }

  const where = (moves: boolean) => (moves ? t('kinds.movesWithHolder') : t('kinds.staysAtSite'))
  const whereOptions = [false, true].map((moves) => (
    <option key={movesValue(moves)} value={movesValue(moves)}>{where(moves)}</option>
  ))
  return (
    <section className="panel" aria-labelledby={`${id}-title`}>
      <h2 id={`${id}-title`}>{t('kinds.title')}</h2>
      <p className="hint">{t('kinds.hint')}</p>
      <Problem error={kinds.error} />
      {kinds.data?.length === 0 && <p className="empty">{t('kinds.empty')}</p>}
      {kinds.data && kinds.data.length > 0 && (
        // The row being edited submits the form below by its id, so that the table sits in no form.
        <table className="data">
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
              <tr key={`${k.id}-edit`}>
                <td>
                  <input form={`${id}-edit`} aria-label={t('kinds.name')} required value={editing.name}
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
                  <button type="submit" form={`${id}-edit`} disabled={action.busy}>{t('action.save')}</button>
                  <button type="button" className="quiet" onClick={() => { setEditing(null); action.clear() }}>
                    {t('action.cancel')}
                  </button>
                </td>
              </tr>
            ) : (
              <tr key={k.id}>
                <td>{k.name}</td>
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
                  <button type="button" className="link" disabled={action.busy}
                    onClick={() => setEditing({ id: k.id, name: k.name, movesWithHolder: k.moves_with_holder, icon: k.icon })}>
                    {t('action.edit')}
                  </button>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      {editing && <form id={`${id}-edit`} onSubmit={save} />}
      <form className="inline-form" onSubmit={add}>
        <label>
          {t('kinds.name')}
          <input required value={adding.name} placeholder={t('kinds.namePlaceholder')}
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
        <button type="submit" disabled={action.busy || !adding.name.trim()}>{t('kinds.add')}</button>
      </form>
      <Problem error={action.error} />
    </section>
  )
}
