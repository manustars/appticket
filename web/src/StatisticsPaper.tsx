// The statistics on paper: what the browser prints of their page in place of it (.statistics-paper in
// index.css), out of sight on the screen. The head says once what every tab goes by, then come the tabs
// given, each from a page of its own, drawn by the same pieces as on the screen (paper.ts).
import { useLayoutEffect } from 'react'
import { createPortal } from 'react-dom'
import { reportHoursWords, useCustomerReport } from './customerReport'
import { countedHoursWords } from './durationWords'
import type { PaperSection } from './everyTab'
import { useI18n } from './i18n/context'
import { OnPaper } from './paper'
import { PerAgentOn } from './PerAgentNotice'
import { dayWords } from './statisticsWords'

/**
 * `fileTitle`: what the browser names the file after. `scope`: the period and the filters in words.
 * `readFrom`: when the reading of the figures began, as some are of that moment and each tab has a read of
 * its own. `note`: what else is to be known of the whole. `ofAgent`: whether they are filtered on an agent.
 */
export function StatisticsPaper({ title, fileTitle, scope, readFrom, note, ofAgent, sections }: {
  title: string
  fileTitle: string
  scope?: string
  readFrom?: number
  note?: string
  ofAgent: boolean
  sections: PaperSection[]
}) {
  const i18n = useI18n()
  const { t, locale, formatTime } = i18n
  const hours = sections.find(({ answer }) => answer.hours)?.answer.hours
  // A customer is not told of figures per agent, nor of the help desk's other SLAs.
  const report = useCustomerReport()
  const since = report ? null : sections[0]?.answer.figuresPerAgent.since
  // Which is the page's title, and is put back when the paper goes.
  useLayoutEffect(() => {
    const before = document.title
    document.title = fileTitle
    return () => { document.title = before }
  }, [fileTitle])
  return createPortal(
    <OnPaper value={true}>
      <div className="statistics-paper">
        <header>
          <h1>{title}</h1>
          {scope && <p className="paper-scope">{scope}</p>}
          {readFrom !== undefined && <p>{t('statistics.paper.readFrom', { at: formatTime(new Date(readFrom).toISOString()) })}</p>}
          {hours && <p>{report ? reportHoursWords(hours, report.sla, i18n) : countedHoursWords(hours, i18n)}</p>}
          {note && <p className="notice">{note}</p>}
          {since && <PerAgentOn since={since} ofAgent={ofAgent} />}
        </header>
        {sections.map(({ tab, answer }) => (
          <section key={tab.id}>
            <h2>{t(tab.label)}</h2>
            {answer.completeFrom && (
              <p className="notice">{t('statistics.completeFrom', { day: dayWords(answer.completeFrom, locale) })}</p>
            )}
            {/* No row leads anywhere on paper (PageLink.tsx). */}
            <div className="statistics-figures">{answer.figures(() => '')}</div>
          </section>
        ))}
      </div>
    </OnPaper>,
    document.body,
  )
}
