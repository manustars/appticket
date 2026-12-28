// A ticket's priority in a list: High and Urgent are tags, as they ask for attention; Low and Normal
// are quiet words.
import type { Priority } from './api/client'
import { useI18n } from './i18n/context'
import { Tag } from './Tag'

const tones = { high: 'warn', urgent: 'danger' } as const

/** `done`: the ticket asks for nothing any more, so that its tag is quiet whichever it is. */
export function PriorityTag({ priority, done = false }: { priority: Priority; done?: boolean }) {
  const { t } = useI18n()
  const word = t(`priority.${priority}`)
  if (priority !== 'high' && priority !== 'urgent') return <span className="muted small">{word}</span>
  return <Tag tone={done ? undefined : tones[priority]}>{word}</Tag>
}
