// The topics tickets are about: one list the help desk keeps for every customer, a tree of at most
// three levels, each topic named in every language of the product (ADR 0016). Agents who manage
// topics add them at the top or under another and rename them; each agent reads them in their own
// language.
import { useId, useState, type FormEvent } from 'react'
import { createTopic, listTopics, renameTopic, type Topic } from './api/client'
import { useI18n } from './i18n/context'
import { languages, locales, type Locale } from './i18n/locale'
import { Problem } from './Problem'
import { useAction, useLoad } from './useAction'

const loadTopics = () => listTopics()

/** How deep the list goes: a topic on the last level has none under it. */
const LEVELS = 3

/** A topic's name in each language of the product, as typed. */
type Names = Record<Locale, string>

const blank = Object.fromEntries(locales.map((l) => [l, ''])) as Names

const trimmed = (names: Names) =>
  Object.fromEntries(locales.map((l) => [l, names[l].trim()])) as Names

const complete = (names: Names) => locales.every((l) => names[l].trim() !== '')

/** The topics in the tree's order, each with its level from 1. */
function flatten(topics: readonly Topic[], level = 1): { topic: Topic; level: number }[] {
  return topics.flatMap((topic) => [{ topic, level }, ...flatten(topic.children, level + 1)])
}

/** A topic's name fields, one per language of the product, each language named in itself. */
function NameFields({ names, onChange, autoFocus }: {
  names: Names
  onChange: (names: Names) => void
  autoFocus?: boolean
}) {
  const { t } = useI18n()
  return locales.map((l, i) => (
    <label key={l}>
      {t('topics.nameIn', { language: languages[l].name })}
      <input lang={l} required value={names[l]} autoFocus={autoFocus && i === 0}
        onChange={(e) => onChange({ ...names, [l]: e.target.value })} />
    </label>
  ))
}

export function AdminTopics({ onSignedOut }: { onSignedOut: () => void }) {
  const { t, locale } = useI18n()
  const topics = useLoad(loadTopics, onSignedOut)
  // Adding and renaming each keep their own refusal, shown beside their own form.
  const action = useAction(onSignedOut)
  const renaming = useAction(onSignedOut)
  const busy = action.busy || renaming.busy
  // The topic being renamed, with what is typed for it.
  const [editing, setEditing] = useState<{ id: string; names: Names } | null>(null)
  const [adding, setAdding] = useState<{ parentId: string; names: Names }>({ parentId: '', names: blank })
  const id = useId()

  const nameOf = (topic: Topic) => topic.names[locale] ?? topic.names.en
  const pathOf = (topic: Topic) => topic.path[locale] ?? topic.path.en
  // Each level in the agent's language, as they read it.
  const byName = (a: Topic, b: Topic) => nameOf(a).localeCompare(nameOf(b), locale)
  const sorted = (list: readonly Topic[]): Topic[] =>
    [...list].sort(byName).map((topic) => ({ ...topic, children: sorted(topic.children) }))
  const tree = topics.data ? sorted(topics.data) : null
  // A topic goes under one that is not on the last level and not retired.
  const parents = tree ? flatten(tree).filter(({ topic, level }) => level < LEVELS && !topic.retired_at) : []

  function add(event: FormEvent) {
    event.preventDefault()
    if (!complete(adding.names)) return
    void action.run(() => createTopic(adding.parentId || null, trimmed(adding.names)))
      .then(async (ok) => {
        if (!ok) return
        // The parent stays chosen, so that several topics go under it one after the other: the
        // one chosen now, should it have changed while the topic was being added.
        setAdding((current) => ({ ...current, names: blank }))
        await topics.reload()
      })
  }

  function save(event: FormEvent) {
    event.preventDefault()
    if (!editing || !complete(editing.names)) return
    void renaming.run(() => renameTopic(editing.id, trimmed(editing.names)))
      .then(async (ok) => {
        if (!ok) return
        setEditing(null)
        await topics.reload()
      })
  }

  function branch(list: readonly Topic[]) {
    return (
      <ul className="topic-tree">
        {list.map((topic) => (
          <li key={topic.id}>
            {editing?.id === topic.id ? (
              <>
                <form className="inline-form" onSubmit={save} aria-label={t('topics.renameNamed', { name: nameOf(topic) })}>
                  <NameFields names={editing.names} autoFocus onChange={(names) => setEditing({ ...editing, names })} />
                  <span className="row-actions">
                    <button type="submit" disabled={busy || !complete(editing.names)}>{t('action.save')}</button>
                    <button type="button" className="quiet" onClick={() => { setEditing(null); renaming.clear() }}>
                      {t('action.cancel')}
                    </button>
                  </span>
                </form>
                <Problem error={renaming.error} />
              </>
            ) : (
              <div className="topic-row">
                <span>{nameOf(topic)}</span>
                <button type="button" className="link" disabled={busy}
                  aria-label={t('topics.renameNamed', { name: nameOf(topic) })}
                  onClick={() => {
                    renaming.clear()
                    setEditing({
                      id: topic.id,
                      names: Object.fromEntries(locales.map((l) => [l, topic.names[l] ?? topic.names.en])) as Names,
                    })
                  }}>
                  {t('topics.rename')}
                </button>
              </div>
            )}
            {topic.children.length > 0 && branch(topic.children)}
          </li>
        ))}
      </ul>
    )
  }

  return (
    <section className="panel" aria-labelledby={`${id}-title`}>
      <h2 id={`${id}-title`}>{t('topics.title')}</h2>
      <p className="hint">{t('topics.hint')}</p>
      <Problem error={topics.error} />
      {tree?.length === 0 && <p className="empty">{t('topics.empty')}</p>}
      {tree && tree.length > 0 && branch(tree)}
      <form className="inline-form" onSubmit={add} aria-labelledby={`${id}-add`}>
        <h3 id={`${id}-add`} className="visually-hidden">{t('topics.add')}</h3>
        <label>
          {t('topics.under')}
          <select value={adding.parentId} onChange={(e) => setAdding({ ...adding, parentId: e.target.value })}>
            <option value="">{t('topics.atTheTop')}</option>
            {parents.map(({ topic }) => <option key={topic.id} value={topic.id}>{pathOf(topic)}</option>)}
          </select>
        </label>
        <NameFields names={adding.names} onChange={(names) => setAdding({ ...adding, names })} />
        <button type="submit" disabled={busy || !complete(adding.names)}>{t('topics.add')}</button>
      </form>
      <Problem error={action.error} />
    </section>
  )
}
