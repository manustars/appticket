// The list of topics as agents read it (ADR 0016): each level by name in their language, and the
// whole tree in one row, each topic followed by the topics under it.
import type { Topic } from './api/client'
import { inLocale, type Locale } from './i18n/locale'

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
