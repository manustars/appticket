// Printing the statistics, by the page's button or by the browser's own command: what is read for it, when
// its paper is in the document (PrintedTabs.tsx), and why nothing was printed.
import { useEffect, useRef, useState } from 'react'
import { flushSync } from 'react-dom'
import { getCustomer, listAllCustomers, listSlas, listTopics, statisticsAgents } from './api/client'
import { reportTabs, slaOf } from './customerReport'
import { ChangedWhileRead, GivenUp, readEveryTab, TabNotRead, whileWanted } from './everyTab'
import { agentsTurnedOnSince, readFilterLists } from './filterNames'
import { useI18n } from './i18n/context'
import type { I18n } from './i18n/translate'
import type { Printed } from './PrintedTabs'
import { statisticsQuery, type StatisticsFilters } from './route'
import { statisticsTabs } from './statisticsTabs'
import { useExport } from './useExport'

/** What is being printed: nothing to read when the page has no figures. */
interface Sheet { printed: Printed | null }

const readLists = { customers: () => listAllCustomers(), topics: () => listTopics(), agents: () => statisticsAgents() }

/**
 * `asked`: what the page asks for now, by `filters`. `onPage`: the figures it shows, null when it shows none,
 * which the browser's own command prints.
 */
export function usePrintedTabs({ asked, filters, onPage, onSignedOut }: {
  asked: string
  filters: StatisticsFilters
  onPage: Printed | null
  onSignedOut: () => void
}): { busy: boolean; failure: string | null; printAll: () => void; printReport: () => void; sheet: Sheet | null } {
  const i18n = useI18n()
  const { busy, error, run } = useExport(asked, onSignedOut)
  const askedNow = useRef<string | null>(asked)
  useEffect(() => {
    askedNow.current = asked
    return () => { askedNow.current = null }
  }, [asked])
  const [sheet, setSheet] = useState<Sheet | null>(null)
  const printAll = () => void run(async () => {
    // What the page asks for when all has come is what it asked for at the start, or there is nothing to print.
    const wanted = () => askedNow.current === asked
    const readFrom = Date.now()
    const lists = await readFilterLists(filters, readLists, wanted)
    const sections = await readEveryTab(statisticsTabs, statisticsQuery(filters), wanted)
    if (agentsTurnedOnSince(lists)) throw new ChangedWhileRead()
    flushSync(() => setSheet({ printed: { sections, filters, lists, readFrom } }))
    window.print()
  })
  // The report for the customer the page is filtered on, whose name and SLA are read with the figures.
  const printReport = () => void run(async () => {
    const wanted = () => askedNow.current === asked
    const readFrom = Date.now()
    const lists = await readFilterLists({ ...filters, customer: '' }, readLists, wanted)
    const customer = await whileWanted(wanted, () => getCustomer(filters.customer))
    const slas = await whileWanted(wanted, () => listSlas())
    const sections = await readEveryTab(reportTabs(statisticsTabs), statisticsQuery(filters), wanted)
    const report = { customer: customer.name, sla: slaOf(customer, slas) }
    flushSync(() => setSheet({ printed: { sections, filters, lists, readFrom, report } }))
    window.print()
  })
  useEffect(() => {
    const before = () => { if (!sheet) flushSync(() => setSheet({ printed: onPage })) }
    const after = () => setSheet(null)
    window.addEventListener('beforeprint', before)
    window.addEventListener('afterprint', after)
    return () => {
      window.removeEventListener('beforeprint', before)
      window.removeEventListener('afterprint', after)
    }
  })
  // A browser that opens no dialog, as where the page that embeds this one forbids it, may never say that
  // printing ended: the paper goes at the latest when the agent is back on the page.
  const shown = sheet !== null
  useEffect(() => {
    if (!shown) return
    const back = () => setSheet(null)
    window.addEventListener('pointerdown', back)
    window.addEventListener('keydown', back)
    return () => {
      window.removeEventListener('pointerdown', back)
      window.removeEventListener('keydown', back)
    }
  }, [shown])
  return { busy, failure: error === null ? null : notPrintedWords(error, i18n), printAll, printReport, sheet }
}

/** Why nothing was printed. */
function notPrintedWords(error: unknown, { t, errorText }: Pick<I18n, 't' | 'errorText'>): string {
  if (error instanceof GivenUp) return t('statistics.printGivenUp')
  if (error instanceof ChangedWhileRead) return t('statistics.printChanged')
  if (error instanceof TabNotRead) return t('statistics.printTabFailed', { tab: t(error.tab.label), reason: errorText(error.reason) })
  return t('statistics.printFailed', { reason: errorText(error) })
}
