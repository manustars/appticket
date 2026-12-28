// A tag: a word or two beside what it is said of (.tag in index.css). Its words say what it is;
// its tone only repeats how much attention that asks for.
import type { ReactNode } from 'react'

/**
 * What a tag is about: attention soon (`warn`), something wrong (`danger`), an add-on's suggestion
 * (`suggest`), what the agent does (`accent`), or what has ended (`ended`: retired, offboarded,
 * departed), outlined with dashes. Without a tone it is quiet.
 */
export type TagTone = 'warn' | 'danger' | 'suggest' | 'accent' | 'ended'

export function Tag({ tone, title, children }: {
  tone?: TagTone
  /** What more there is to know under the pointer, which nothing may depend on. */
  title?: string
  children: ReactNode
}) {
  return <span className={tone ? `tag ${tone}` : 'tag'} title={title}>{children}</span>
}
