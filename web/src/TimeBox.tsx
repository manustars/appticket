// A headline figure of how long tickets take, on the Overview and on the Times tab of the statistics:
// a duration in the hours counted, how many tickets it is of when they are few, and its change
// against the period before; and what is said of the tickets that have none.
import type { StatisticsHours, StatisticsTimeFigure } from './api/client'
import { CountBox } from './CountBox'
import { durationWords, fewWords, leftOutWords, noTimeWords, timeChangeWords } from './durationWords'
import { Change } from './FigureBox'
import { useI18n } from './i18n/context'

const figures = { median: 'median_seconds', nine: 'nine_in_ten_seconds' } as const
const labels = {
  firstResponse: { median: 'statistics.times.firstResponseMedian', nine: 'statistics.times.firstResponseNine' },
  solution: { median: 'statistics.times.solutionMedian', nine: 'statistics.times.solutionNine' },
} as const

/** `told`: the time in the middle, or the one nine tickets in ten took no longer than. */
export function TimeBox({ of, told, figure, hours }: {
  of: keyof typeof labels
  told: keyof typeof figures
  figure: StatisticsTimeFigure
  hours: StatisticsHours
}) {
  const i18n = useI18n()
  const { t } = i18n
  const usual = hours.day_seconds
  const few = fewWords(figure, i18n)
  const none = noTimeWords([figure], t(of === 'solution' ? 'statistics.times.solutionNone' : 'statistics.times.waitNone'), i18n)
  return (
    <CountBox label={t(labels[of][told])} value={durationWords(figure[figures[told]], figure.day_seconds, i18n, usual)} empty={figure.tickets === 0}
      line={(
        <>
          {none && <>{none}<br /></>}
          {!none && told === 'nine' && <>{t('statistics.times.nineLine')}<br /></>}
          {few && <>{few}<br /></>}
          <Change {...timeChangeWords(figure, figures[told], usual, i18n)} />
        </>
      )} />
  )
}

/** Which tickets are in none of the times, and why; nothing when none is left out. */
export function TimesLeftOut({ first, solution }: { first: StatisticsTimeFigure; solution: StatisticsTimeFigure }) {
  const words = leftOutWords(first, solution, useI18n())
  return words.length > 0 && <p className="notice">{words.join(' ')}</p>
}
