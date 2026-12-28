// The topics tickets are about: one list the help desk keeps for every customer, a tree of at most
// three levels, each topic named in every language of the product (ADR 0016). Agents who manage
// topics add them at the top or under another, rename them, move them, hide them from requesters,
// retire them and bring them back; each agent reads them in their own language. Retired topics are
// shown apart, where they are moved and brought back.
import { useId, useRef, useState, type FormEvent } from 'react'
import {
  bringTopicBack, createTopic, listTopics, markTopicForRequesters, moveTopic, renameTopic, retireTopic,
  type Topic,
} from './api/client'
import { Card } from './Card'
import { useI18n } from './i18n/context'
import { inLocale, languages, locales, type Locale } from './i18n/locale'
import { Problem } from './Problem'
import { Tag } from './Tag'
import { flatten, sightOf, sortedByName } from './topicTree'
import { useAction, useLoad } from './useAction'
import { focusFirstInput, useKeyboardPlace } from './useKeyboardPlace'
import { WaitingButton } from './WaitingButton'

const loadTopics = () => listTopics()

/** How deep the list goes: a topic on the last level has none under it. */
const LEVELS = 3

/** A topic's name in each language of the product, as typed. */
type Names = Record<Locale, string>

const blank = Object.fromEntries(locales.map((l) => [l, ''])) as Names

const trimmed = (names: Names) =>
  Object.fromEntries(locales.map((l) => [l, names[l].trim()])) as Names

const complete = (names: Names) => locales.every((l) => names[l].trim() !== '')

/** How many levels go under a topic, retired topics included, as the core counts them on a move. */
const levelsUnder = (topic: Topic): number =>
  Math.max(0, ...topic.children.map((child) => 1 + levelsUnder(child)))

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
  const { t, locale, formatTime } = useI18n()
  const topics = useLoad(loadTopics, onSignedOut)
  // Adding, renaming and the other changes each keep their own refusal, shown beside the form or
  // the topic that asked.
  const action = useAction(onSignedOut)
  const renaming = useAction(onSignedOut)
  const changing = useAction(onSignedOut)
  const busy = action.busy || renaming.busy || changing.busy
  // The topic being renamed, with what is typed for it.
  const [editing, setEditing] = useState<{ id: string; names: Names } | null>(null)
  // The topic last renamed: its refusal shows beside it, also when that comes after Cancel.
  const [renamed, setRenamed] = useState<string | null>(null)
  // The topic being moved, with where it is to go: '' for the top of the list.
  const [moving, setMoving] = useState<{ id: string; parentId: string } | null>(null)
  // The topic the last move, mark, retirement or bringing back was about, beside which its refusal shows.
  const [changed, setChanged] = useState<string | null>(null)
  // The topic being added; null while its form is closed.
  const [adding, setAdding] = useState<{ parentId: string; names: Names } | null>(null)
  const addButton = useRef<HTMLButtonElement>(null)
  const placeKeyboard = useKeyboardPlace()
  const id = useId()
  // The buttons the keyboard goes back to on a topic: every topic, retired or not, can be renamed.
  const renameId = (topicId: string) => `${id}-rename-${topicId}`
  const moveId = (topicId: string) => `${id}-move-${topicId}`

  const nameOf = (topic: Topic) => inLocale(topic.names, locale)
  // A topic's path names its actions for screen readers, not its name: names repeat among topics
  // under different parents.
  const pathOf = (topic: Topic) => inLocale(topic.path, locale)
  // The whole tree, retired topics included, as the core counts levels with them; the tree shown
  // leaves them out, and with them the topics under them, all retired too.
  const tree = topics.data ? sortedByName(topics.data, locale) : null
  const all = tree ? flatten(tree) : []
  const shown = (list: readonly Topic[]) => list.filter((topic) => !topic.retired_at)
  const byId = new Map(all.map(({ topic }) => [topic.id, topic]))
  const retired = all
    .filter(({ topic }) => topic.retired_at)
    .map(({ topic }) => topic)
    .sort((a, b) => pathOf(a).localeCompare(pathOf(b), locale))
  // A topic goes under one that is not on the last level and not retired.
  const parents = all.filter(({ topic, level }) => level < LEVELS && !topic.retired_at)

  /** Where `topic` can go: under an active topic that is neither it nor under it, with room for the levels under it. */
  function destinations(topic: Topic) {
    const room = LEVELS - 1 - levelsUnder(topic)
    const inside = new Set(flatten([topic]).map(({ topic }) => topic.id))
    return parents.filter(({ topic: parent, level }) => level <= room && !inside.has(parent.id))
  }

  /** Whether `topic` can go anywhere but where it is: the top of the list, or a destination. */
  const movable = (topic: Topic) =>
    topic.parent_id !== null || destinations(topic).length > 0

  function closeAdding() {
    setAdding(null)
    action.clear()
    addButton.current?.focus()
  }

  function add(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    const form = event.currentTarget
    const from = document.activeElement
    if (!adding || !complete(adding.names)) return
    void action.run(() => createTopic(adding.parentId || null, trimmed(adding.names)))
      .then(async (ok) => {
        if (!ok) return
        // The parent stays chosen, so that several topics go under it one after the other: the
        // one chosen now, should it have changed while the topic was being added.
        setAdding((current) => current && { ...current, names: blank })
        focusFirstInput(form, from)
        await topics.reload()
      })
  }

  function closeRenaming(topicId: string, from: Element) {
    setEditing(null)
    renaming.clear()
    placeKeyboard(from, renameId(topicId))
  }

  function save(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    const form = event.currentTarget
    if (!editing || !complete(editing.names)) return
    setRenamed(editing.id)
    void renaming.run(() => renameTopic(editing.id, trimmed(editing.names)))
      .then(async (ok) => {
        if (!ok) return
        closeRenaming(editing.id, form)
        await topics.reload()
      })
  }

  /**
   * Makes a change to `topic`, then reads the list again, also after a refusal: the list may have
   * changed meanwhile. When `from`, what was pressed or its form, is gone then, the keyboard goes on
   * to the first of `next`, the ids of buttons, that is there.
   */
  function change(topic: Topic, from: Element, run: () => Promise<void>, next: string[] = []) {
    setChanged(topic.id)
    void changing.run(run).then(async () => {
      await topics.reload()
      placeKeyboard(from, ...next)
    })
  }

  // Once a topic is moved, and also once one is retired or brought back, whichever topic the form is
  // on: that one may show in the other list by then, where the form would follow it.
  const closeMoving = () => setMoving(null)

  function move(event: FormEvent<HTMLFormElement>, topic: Topic) {
    event.preventDefault()
    if (!moving || moving.parentId === (topic.parent_id ?? '')) return
    // The keyboard goes with the topic, to the button that opened the form, if it can still move.
    change(topic, event.currentTarget, () => moveTopic(topic.id, moving.parentId || null).then(closeMoving),
      [moveId(topic.id), renameId(topic.id)])
  }

  /** The topics retiring `topic` retires with it: those under it not retired yet, in the tree's order. */
  const goingWith = (topic: Topic): Topic[] =>
    shown(topic.children).flatMap((child) => [child, ...goingWith(child)])

  /** The rename buttons of the topic after and the one before in a list, or else `topic`'s own. */
  const beside = (topic: Topic, after: Topic | undefined, before: Topic | undefined) =>
    [after, before, topic].flatMap((one) => (one ? [renameId(one.id)] : []))

  function retire(topic: Topic, from: Element) {
    // Each by its path, one to a line: names alone repeat among topics under different parents.
    const going = goingWith(topic)
    const question = going.length > 0
      ? t('topics.confirmRetireBranch', {
        name: pathOf(topic), count: going.length, topics: going.map(pathOf).join('\n'),
      })
      : t('topics.confirmRetire', { name: pathOf(topic) })
    if (!window.confirm(question)) return
    // The keyboard stays in the tree: on the topic after those that go, or on the one before.
    const list = all.map((entry) => entry.topic).filter((other) => !other.retired_at)
    const at = list.findIndex(({ id }) => id === topic.id)
    change(topic, from, () => retireTopic(topic.id).then(closeMoving), beside(topic, list[at + going.length + 1], list[at - 1]))
  }

  function bringBack(topic: Topic, from: Element) {
    // The same the other way: the keyboard stays among the retired topics.
    const at = retired.findIndex(({ id }) => id === topic.id)
    change(topic, from, () => bringTopicBack(topic.id).then(closeMoving), beside(topic, retired[at + 1], retired[at - 1]))
  }

  function startRenaming(topic: Topic) {
    renaming.clear()
    setMoving(null)
    setEditing({
      id: topic.id,
      names: Object.fromEntries(locales.map((l) => [l, topic.names[l] ?? topic.names.en])) as Names,
    })
  }

  function renameForm(topic: Topic) {
    if (!editing) return null
    return (
      <form className="inline-form" onSubmit={save} aria-label={t('topics.renameNamed', { name: pathOf(topic) })}>
        <NameFields names={editing.names} autoFocus onChange={(names) => setEditing({ ...editing, names })} />
        <span className="row-actions">
          <WaitingButton type="submit" disabled={!complete(editing.names)} busy={busy}>{t('action.save')}</WaitingButton>
          <button type="button" className="quiet" onClick={(e) => closeRenaming(topic.id, e.currentTarget)}>
            {t('action.cancel')}
          </button>
        </span>
      </form>
    )
  }

  function moveForm(topic: Topic) {
    if (!moving) return null
    const current = topic.parent_id ?? ''
    return (
      <form className="inline-form" onSubmit={(e) => move(e, topic)} aria-label={t('topics.moveNamed', { name: pathOf(topic) })}>
        <label>
          {t('topics.under')}
          <select autoFocus value={moving.parentId} onChange={(e) => setMoving({ ...moving, parentId: e.target.value })}>
            <option value="">{t('topics.atTheTop')}</option>
            {destinations(topic).map(({ topic: parent }) => (
              <option key={parent.id} value={parent.id}>{pathOf(parent)}</option>
            ))}
          </select>
        </label>
        <span className="row-actions">
          <WaitingButton type="submit" disabled={moving.parentId === current} busy={busy}>{t('topics.move')}</WaitingButton>
          <button type="button" className="quiet"
            onClick={(e) => {
              setMoving(null)
              changing.clear()
              placeKeyboard(e.currentTarget, moveId(topic.id))
            }}>
            {t('action.cancel')}
          </button>
        </span>
      </form>
    )
  }

  /** The action opening the move field under `topic`, left out when the topic can go nowhere else. */
  function moveButton(topic: Topic) {
    if (!movable(topic)) return null
    return (
      <WaitingButton id={moveId(topic.id)} className="link" busy={busy}
        aria-label={t('topics.moveNamed', { name: pathOf(topic) })} aria-expanded={moving?.id === topic.id}
        onClick={() => {
          changing.clear()
          setEditing(null)
          // The field starts where the topic is; under a retired topic, which it is not offered,
          // at the top.
          const here = destinations(topic).some(({ topic: parent }) => parent.id === topic.parent_id)
          setMoving(moving?.id === topic.id ? null : { id: topic.id, parentId: here ? topic.parent_id ?? '' : '' })
        }}>
        {t('topics.move')}
      </WaitingButton>
    )
  }

  /** What requesters get of a topic, in words; a topic hidden from them has them in a tag. */
  function requesterSight(topic: Topic) {
    const sight = sightOf(topic)
    if (sight === 'shown') return <span className="hint">{t('topics.shown')}</span>
    return <Tag>{t(`topics.${sight}`)}</Tag>
  }

  function renameButton(topic: Topic) {
    return (
      <WaitingButton id={renameId(topic.id)} className="link" busy={busy} aria-label={t('topics.renameNamed', { name: pathOf(topic) })}
        onClick={() => startRenaming(topic)}>
        {t('topics.rename')}
      </WaitingButton>
    )
  }

  function branch(list: readonly Topic[]) {
    return (
      <ul className="topic-tree">
        {shown(list).map((topic) => (
          <li key={topic.id}>
            {editing?.id === topic.id ? renameForm(topic) : (
              <div className="topic-row">
                <strong>{nameOf(topic)}</strong>
                <span className="topic-actions">
                  {requesterSight(topic)}
                  {renameButton(topic)}
                  {moveButton(topic)}
                  <WaitingButton className="link" busy={busy}
                    aria-label={t(topic.seen_by_requesters ? 'topics.hideNamed' : 'topics.showNamed', { name: pathOf(topic) })}
                    onClick={(e) => change(topic, e.currentTarget, () => markTopicForRequesters(topic.id, !topic.seen_by_requesters))}>
                    {t(topic.seen_by_requesters ? 'topics.hide' : 'topics.show')}
                  </WaitingButton>
                  <WaitingButton className="link" busy={busy} aria-label={t('topics.retireNamed', { name: pathOf(topic) })}
                    onClick={(e) => retire(topic, e.currentTarget)}>
                    {t('topics.retire')}
                  </WaitingButton>
                </span>
              </div>
            )}
            {renamed === topic.id && <Problem error={renaming.error} />}
            {moving?.id === topic.id && moveForm(topic)}
            {changed === topic.id && <Problem error={changing.error} />}
            {shown(topic.children).length > 0 && branch(topic.children)}
          </li>
        ))}
      </ul>
    )
  }

  return (
    <Card className="topics" title={t('topics.title')} line={t('topics.hint')} actions={
      <WaitingButton ref={addButton} className="primary" aria-expanded={adding !== null} busy={busy}
        onClick={() => (adding ? closeAdding() : setAdding({ parentId: '', names: blank }))}>
        {t('topics.add')}
      </WaitingButton>
    }>
      {adding && (
        <form className="inline-form" onSubmit={add} aria-label={t('topics.add')}>
          <label>
            {t('topics.under')}
            <select autoFocus value={adding.parentId} onChange={(e) => setAdding({ ...adding, parentId: e.target.value })}>
              <option value="">{t('topics.atTheTop')}</option>
              {parents.map(({ topic }) => <option key={topic.id} value={topic.id}>{pathOf(topic)}</option>)}
            </select>
          </label>
          <NameFields names={adding.names} onChange={(names) => setAdding({ ...adding, names })} />
          <span className="row-actions">
            <WaitingButton type="submit" disabled={!complete(adding.names)} busy={busy}>{t('action.add')}</WaitingButton>
            <WaitingButton className="quiet" busy={busy} onClick={closeAdding}>{t('action.close')}</WaitingButton>
          </span>
        </form>
      )}
      <Problem error={action.error} />
      <Problem error={topics.error} />
      {tree && shown(tree).length === 0 && <p className="empty">{t('topics.empty', { action: t('topics.add') })}</p>}
      {tree && shown(tree).length > 0 && branch(tree)}
      {retired.length > 0 && (
        <>
          <h3 id={`${id}-retired`}>{t('topics.retired')}</h3>
          <p className="hint">{t('topics.retiredHint')}</p>
          <ul className="topic-tree" aria-labelledby={`${id}-retired`}>
            {retired.map((topic) => {
              const parent = topic.parent_id ? byId.get(topic.parent_id) : undefined
              return (
                <li key={topic.id}>
                  {editing?.id === topic.id ? renameForm(topic) : (
                    <div className="topic-row">
                      <strong>{pathOf(topic)}</strong>
                      <span className="topic-actions">
                        {topic.retired_at && (
                          <Tag tone="ended">{t('topics.retiredOn', { date: formatTime(topic.retired_at) })}</Tag>
                        )}
                        {renameButton(topic)}
                        {moveButton(topic)}
                        {!parent?.retired_at && (
                          <WaitingButton className="link" busy={busy} aria-label={t('topics.bringBackNamed', { name: pathOf(topic) })}
                            onClick={(e) => bringBack(topic, e.currentTarget)}>
                            {t('topics.bringBack')}
                          </WaitingButton>
                        )}
                      </span>
                    </div>
                  )}
                  {/* Why it cannot be brought back yet, as a sentence under it rather than among its actions. */}
                  {parent?.retired_at && <p className="hint">{t('topics.parentRetired', { name: pathOf(parent) })}</p>}
                  {renamed === topic.id && <Problem error={renaming.error} />}
                  {moving?.id === topic.id && moveForm(topic)}
                  {changed === topic.id && <Problem error={changing.error} />}
                </li>
              )
            })}
          </ul>
        </>
      )}
    </Card>
  )
}
