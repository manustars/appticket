// The Overview of the statistics: how many tickets come in and how many are solved.
import type { StatisticsFigure, StatisticsOverview } from './api/client'
import { CountBox } from './CountBox'
import { useI18n } from './i18n/context'
import { changeWords } from './statisticsWords'

export function StatisticsOverviewTab({ answer }: { answer: StatisticsOverview }) {
  const { t } = useI18n()
  return (
    <div className="count-boxes">
      <Figure label={t('statistics.opened')} figure={answer.opened} />
      <Figure label={t('statistics.resolved')} figure={answer.resolved} />
    </div>
  )
}

/** A figure in its box, with its change against the period before under it. */
function Figure({ label, figure }: { label: string; figure: StatisticsFigure }) {
  const i18n = useI18n()
  const { arrow, words } = changeWords(figure, i18n)
  return (
    <CountBox label={label} value={i18n.formatNumber(figure.value)} empty={figure.value === 0}
      // The words say what the arrow does.
      line={<>{arrow && <span aria-hidden="true">{arrow} </span>}{words}</>} />
  )
}
