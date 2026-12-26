// A headline figure of the statistics: a count box with the change against the period before.
import type { StatisticsFigure } from './api/client'
import { CountBox } from './CountBox'
import { useI18n } from './i18n/context'
import { changeWords } from './statisticsWords'

export function FigureBox({ label, figure }: { label: string; figure: StatisticsFigure }) {
  const i18n = useI18n()
  const { arrow, words } = changeWords(figure, i18n)
  return (
    <CountBox label={label} value={i18n.formatNumber(figure.value)} empty={figure.value === 0}
      // The words say what the arrow does.
      line={<>{arrow && <span aria-hidden="true">{arrow} </span>}{words}</>} />
  )
}
