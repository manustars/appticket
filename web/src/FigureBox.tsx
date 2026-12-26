// A headline figure of the statistics: a count box with the change against the period before, in the
// words of `change` where those of what is counted are not the usual ones.
import type { StatisticsFigure } from './api/client'
import { CountBox } from './CountBox'
import { useI18n } from './i18n/context'
import { changeWords } from './statisticsWords'

/** The change against the period before: the words say what the arrow does. */
export function Change({ arrow, words }: ReturnType<typeof changeWords>) {
  return <>{arrow && <span aria-hidden="true">{arrow} </span>}{words}</>
}

export function FigureBox({ label, figure, change = changeWords }: {
  label: string
  figure: StatisticsFigure
  change?: typeof changeWords
}) {
  const i18n = useI18n()
  return (
    <CountBox label={label} value={i18n.formatNumber(figure.value)} empty={figure.value === 0}
      line={<Change {...change(figure, i18n)} />} />
  )
}
