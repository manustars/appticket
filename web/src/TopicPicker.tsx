// A ticket's topic, chosen level by level from the list of topics (ADR 0016): the first field holds
// the top of the list, and each topic chosen offers the topics under it in a field of its own, where
// the agent may also stop. Agents choose among every active topic, those hidden from requesters
// included; a retired topic shows only while it is the ticket's own. The portal offers requesters
// the topics they may choose, from a list of its own.
import { useEffect, useRef } from 'react'
import { listTopics, type TicketTopic } from './api/client'
import { useI18n } from './i18n/context'
import { inLocale } from './i18n/locale'
import { Problem } from './Problem'
import { chainTo, type PickableTopic } from './topicTree'
import { CompactSelect } from './CompactSelect'
import { useLoad } from './useAction'

const loadTopics = () => listTopics()

/** A ticket's topic by its full path in the agent's language, a retired one marked so in words. */
export function TopicPath({ topic }: { topic: TicketTopic }) {
  const { t, locale } = useI18n()
  const path = inLocale(topic.path, locale)
  return topic.retired_at ? t('ticket.topicRetired', { name: path }) : path
}

interface Common {
  /**
   * The topic chosen: a ticket's, with the path to show it by before the list arrives or while the
   * list lacks it, or one chosen from the list, as in the form of a new ticket.
   */
  topic: Pick<TicketTopic, 'id'> & Partial<Pick<TicketTopic, 'path'>> | null
  /** While a change is on its way. */
  busy: boolean
  /** Called with the topic chosen, or null for none; resolves to whether the core took it. */
  onChoose: (topicId: string | null) => Promise<boolean>
  onSignedOut: () => void
  /** Where the topics come from (keep it stable): the agents' list of every topic by default. */
  load?: () => Promise<PickableTopic[]>
  /** Told of the topics each time they are read (keep it stable). */
  onTopics?: (topics: PickableTopic[]) => void
}

interface Fields {
  compact?: false
  /** The id of the first field, which the label beside it names. */
  id: string
  /** A topic must be chosen: the first field asks for one rather than offering none. */
  required?: boolean
}

/** Compact selects in a row, each with its label inside: the open ticket's controls. */
interface Compact {
  compact: true
  id?: never
  required?: never
}

type Props = Common & (Fields | Compact)

export function TopicPicker({ id, topic, busy, onChoose, onSignedOut, load = loadTopics, required = false, compact = false, onTopics }: Props) {
  const { t, locale } = useI18n()
  const topics = useLoad(load, onSignedOut)
  useEffect(() => {
    if (topics.data) onTopics?.(topics.data)
  }, [topics.data, onTopics])
  const nameOf = (x: PickableTopic) => inLocale(x.names, locale)
  const found = topic && topics.data ? chainTo(topics.data, topic.id) : null
  // A topic added after the list was read, which another agent gave the ticket: read it again,
  // once for that topic.
  const reloadedFor = useRef<string | null>(null)
  const unknownId = topic && topics.data && !found ? topic.id : null
  const { reload } = topics
  useEffect(() => {
    if (unknownId === null || reloadedFor.current === unknownId) return
    reloadedFor.current = unknownId
    void reload()
  }, [unknownId, reload])

  function choose(topicId: string | null) {
    // A refusal may come from a list changed since it was read, a topic retired meanwhile: read it
    // again, so that the fields offer what the core takes.
    void onChoose(topicId).then((ok) => {
      if (!ok) void reload()
    })
  }

  const chain = found ?? []
  // The fields, one per level: the top of the list, then the topics under each one chosen, as long
  // as there are any to offer.
  const levels: { options: PickableTopic[]; above: PickableTopic | null }[] = []
  let offered: readonly PickableTopic[] = topics.data ?? []
  for (let level = 0; level === 0 || chain[level - 1]; level++) {
    const chosen = chain[level]
    const options = offered
      .filter((x) => !x.retired_at || x.id === chosen?.id)
      .sort((a, b) => nameOf(a).localeCompare(nameOf(b), locale))
    if (level > 0 && options.length === 0) break
    levels.push({ options, above: level > 0 ? chain[level - 1] : null })
    if (!chosen) break
    offered = chosen.children
  }

  return (
    <div className={compact ? 'topic-picker compact' : 'topic-picker'}>
      {levels.map(({ options, above }, level) => {
        const under = above ? t('ticket.topicUnder', { name: nameOf(above) }) : undefined
        const value = chain[level]?.id ?? (level === 0 && topic ? topic.id : '')
        const chosen = (topicId: string) => choose(topicId || (above ? above.id : null))
        const choices = (
          <>
            {/* Stopping at a level gives the ticket the topic above, which the core refuses once
                retired unless it is the ticket's own. */}
            {(!above?.retired_at || above.id === topic?.id) && (
              <option value="">
                {above ? t('ticket.topicNoMore') : required ? t('ticket.topicChoose') : t('ticket.noTopic')}
              </option>
            )}
            {options.map((x) => (
              <option key={x.id} value={x.id}>
                {x.retired_at ? t('ticket.topicRetired', { name: nameOf(x) }) : nameOf(x)}
              </option>
            ))}
            {/* The ticket's topic before the list arrives, or one the list does not have yet: by its path. */}
            {level === 0 && topic?.path && !found && <option value={topic.id}>{inLocale(topic.path, locale)}</option>}
          </>
        )
        const key = above?.id ?? 'top'
        return compact ? (
          <CompactSelect key={key} label={above ? <span aria-hidden="true">›</span> : t('ticket.topic')} name={under}
            value={value} disabled={!topics.data} busy={busy} onChange={chosen}>
            {choices}
          </CompactSelect>
        ) : (
          <select key={key} id={level === 0 ? id : undefined} aria-label={under} required={required && level === 0}
            value={value} disabled={busy || !topics.data} onChange={(e) => chosen(e.target.value)}>
            {choices}
          </select>
        )
      })}
      <Problem error={topics.error} />
    </div>
  )
}
