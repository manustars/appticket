// A share of deadlines met against the one to respect, in the cell of a table and as the words that
// judge it, on the SLA tab and on the Customers and assets tab of the statistics.
import type { ReactNode } from 'react'
import type { StatisticsShare } from './api/client'
import { useI18n } from './i18n/context'
import { MeasureBar } from './MeasureBar'
import { metWords, percentWords } from './statisticsWords'

/** Whether a share is at least the one to respect: a tick or an arrow down, with the words that say it. */
export function Verdict({ respected, children }: { respected: StatisticsShare['respected']; children: ReactNode }) {
  return (
    <span className={respected ? 'verdict respected' : 'verdict under'}>
      <svg viewBox="0 0 16 16" width="13" height="13" aria-hidden="true" focusable="false" fill="none"
        stroke="currentColor" strokeWidth="2.2" strokeLinecap="round" strokeLinejoin="round">
        <path d={respected ? 'M3 8.5 6.5 12 13 4.5' : 'M8 3v10M4 9l4 4 4-4'} />
      </svg>
      {children}
    </span>
  )
}

/** A share as a bar with a mark at the one to respect, its words, and what `children` add under it. */
export function ShareCell({ share, toRespect, children }: { share: StatisticsShare; toRespect: number; children?: ReactNode }) {
  const i18n = useI18n()
  const { t } = i18n
  return (
    <td>
      {share.of === 0 ? <span className="muted">{t('statistics.sla.noneEnded')}</span> : (
        <span className={share.respected ? 'share respected' : 'share under'}>
          <MeasureBar fill={(share.percent ?? 0) / 100} mark={toRespect / 100} />
          <strong>{percentWords(share, i18n)}</strong>
          {!share.respected && <Verdict respected={false}><span className="visually-hidden">{t('statistics.sla.under')}</span></Verdict>}
        </span>
      )}
      {share.of > 0 && <span className="chart-note">{metWords(share, i18n)}</span>}
      {children && <span className="chart-note">{children}</span>}
    </td>
  )
}
