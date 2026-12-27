// Parts of what an SLA says, as the customer's page and the administration show them: its closed
// days and its times by priority, in the words of slaWords.ts.
import type { SlaContent } from './api/client'
import { useI18n } from './i18n/context'
import { useOnPaper } from './paper'
import { closedDates, closedDaysWords, coverageWords, timesWords } from './slaWords'

/** Which days are closed, those listed by hand unfolded on demand, and at once on paper; `say` puts the words in a sentence. */
export function SlaClosedDays({ content, say = (words) => words }: {
  content: SlaContent
  say?: (words: string) => string
}) {
  const i18n = useI18n()
  const onPaper = useOnPaper()
  const words = say(closedDaysWords(content, i18n))
  const dates = closedDates(content, i18n.locale)
  if (!dates) return words
  if (onPaper) return `${words}: ${dates}`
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

/** The coverage, the closed days and the times of an SLA, in words. */
export function SlaSays({ content }: { content: SlaContent }) {
  const i18n = useI18n()
  const { t } = i18n
  return (
    <dl className="label-values">
      <div><dt>{t('customer.slaCoverage')}</dt><dd>{coverageWords(content, i18n)}</dd></div>
      <div>
        <dt>{t('customer.slaClosedDays')}</dt>
        <dd><SlaClosedDays content={content} /></dd>
      </div>
      <div>
        <dt>{t('customer.slaTimes')}</dt>
        <dd><SlaTimes content={content} /></dd>
      </div>
    </dl>
  )
}
