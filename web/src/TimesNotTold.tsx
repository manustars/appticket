// What the statistics say in place of times and deadlines while they are filtered on an agent: the core
// leaves them out (docs/domain-rules.md, "Statistics"), all of them together.
import { Card } from './Card'
import { useI18n } from './i18n/context'

/** The answer of a tab where times and deadlines are told: its `Figures` of them are all there. */
export type WithTimes<Answer, Figures extends keyof Answer> = Answer & { [Figure in Figures]-?: NonNullable<Answer[Figure]> }

export function TimesNotTold() {
  const { t } = useI18n()
  return <Card title={t('statistics.notPerAgent.title')}><p className="empty">{t('statistics.notPerAgent')}</p></Card>
}
