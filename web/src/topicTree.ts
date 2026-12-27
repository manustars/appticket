// The list of topics as agents read it (ADR 0016): each level by name in their language, and the
// whole tree in one row, each topic followed by the topics under it; and the way down the tree to
// a topic, as the agents' and the portal's pickers walk it.
import type { Topic } from './api/client'
import { inLocale, type Locale } from './i18n/locale'

/** A topic the picker offers, with the topics under it: from the agents' list or the portal's. */
export interface PickableTopic {
  id: string
  names: Record<string, string>
  /** Set on a retired topic, which the agents' list keeps. */
  retired_at?: string | null
  children: PickableTopic[]
}

/** The tree with each level by name in `locale`. */
export function sortedByName(topics: readonly Topic[], locale: Locale): Topic[] {
  return [...topics]
    .sort((a, b) => inLocale(a.names, locale).localeCompare(inLocale(b.names, locale), locale))
    .map((topic) => ({ ...topic, children: sortedByName(topic.children, locale) }))
}

/** The topics in the tree's order, each followed by the topics under it, each with its level from 1. */
export function flatten(topics: readonly Topic[], level = 1): { topic: Topic; level: number }[] {
  return topics.flatMap((topic) => [{ topic, level }, ...flatten(topic.children, level + 1)])
}

/** The topics from the top of the list down to the topic `id`, or null when the list has no such topic. */
export function chainTo(topics: readonly PickableTopic[], id: string): PickableTopic[] | null {
  for (const topic of topics) {
    if (topic.id === id) return [topic]
    const below = chainTo(topic.children, id)
    if (below) return [topic, ...below]
  }
  return null
}

/** What requesters get of a topic: it is `shown`, `hidden` by its own mark, or hidden with a topic above it. */
export type RequesterSight = 'shown' | 'hidden' | 'hiddenAbove'

export function sightOf(topic: Pick<Topic, 'seen_by_requesters' | 'requesters_see'>): RequesterSight {
  if (!topic.seen_by_requesters) return 'hidden'
  return topic.requesters_see ? 'shown' : 'hiddenAbove'
}
