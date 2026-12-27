// Parts of what an SLA says, as the customer's page and the administration show them: its closed
// days and its times by priority, in the words of slaWords.ts.
import type { SlaContent } from './api/client'
import { useI18n } from './i18n/context'
import { closedDates, closedDaysWords, timesWords } from './slaWords'

/** Which days are closed, those listed by hand unfolded on demand; `say` puts the words in a sentence. */
export function SlaClosedDays({ content, say = (words) => words }: {
  content: SlaContent
  say?: (words: string) => string
}) {
  const i18n = useI18n()
  const words = say(closedDaysWords(content, i18n))
  const dates = closedDates(content, i18n.locale)
  if (!dates) return words
  return (
    <details>
      <summary>{words}</summary>
      {dates}
    </details>
  )
}

/** The times of each priority, a line each, the most urgent first. */
export function SlaTimes({ content }: { content: SlaContent }) {
  const i18n = useI18n()
  return (
    <ul className="sla-times">
      {timesWords(content, i18n).map(({ priority, words }) => (
        <li key={priority}><strong>{i18n.t(`priority.${priority}`)}</strong>: {words}</li>
      ))}
    </ul>
  )
}
