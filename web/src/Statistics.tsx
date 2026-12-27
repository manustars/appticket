// Statistics: one page with a tab for each group of figures (statisticsTabs.tsx), all read for the
// period and the filters on top, which the address keeps. The core counts every figure; the page
// draws what it is answered.
import { useCallback, useEffect, useId, useRef, useState } from 'react'
import { flushSync } from 'react-dom'
import { listAllCustomers, listTopics, Refused, statisticsAgents, statisticsExport, type CustomerSummary, type StatisticsAgent, type Topic } from './api/client'
import { CompactDate } from './CompactDate'
import { CompactSelect } from './CompactSelect'
import { download } from './download'
import { ChangedWhileRead, GivenUp, namesKnown, readEveryTab, TabNotRead, type PaperSection } from './everyTab'
import { AgentOptions, CustomerOptions, TopicOptions } from './FilterOptions'
import { countedHoursWords } from './durationWords'
import { useI18n } from './i18n/context'
import { inLocale } from './i18n/locale'
import type { I18n } from './i18n/translate'
import { PageHead } from './PageHead'
import { PerAgentAsItIs, PerAgentOn } from './PerAgentNotice'
import { Problem } from './Problem'
import {
  defaultStatisticsFilters,
  go,
  onlyOfTickets,
  origins,
  replace,
  statisticsHref,
  statisticsPeriods,
  statisticsQuery,
  type StatisticsFilters,
} from './route'
import { Segmented } from './Segmented'
import { priorities } from './slaWords'
import { StatisticsPaper } from './StatisticsPaper'
import { shownStatisticsTab, statisticsTabs, type TabAnswer } from './statisticsTabs'
import { beingTyped, dayWords, filterWords, periodProblem, periodWords, type FilterNames } from './statisticsWords'
import { Tabs } from './Tabs'
import { flatten } from './topicTree'
import { useAction, useLoad, type Action } from './useAction'
import { WaitingButton } from './WaitingButton'

const loadCustomers = () => listAllCustomers()
const loadTopics = () => listTopics()

/** An answer with what it was asked for, which the page's head says with it. */
interface Answered extends TabAnswer {
  tab: string
  filters: StatisticsFilters
  readAt: number
}

/** What is printed in place of the page: the figures of some tabs, all for the same filters. */
interface Sheet {
  sections: PaperSection[]
  filters: StatisticsFilters
  names: FilterNames
  readAt: number
}

/** `tab`: the word the address names the tab by; null when it names none. */
export function Statistics({ tab: named, filters, onSignedOut }: {
  tab: string | null
  filters: StatisticsFilters
  onSignedOut: () => void
}) {
  const i18n = useI18n()
  const { t, locale, errorText } = i18n
  const tab = shownStatisticsTab(named)
  const customers = useLoad<CustomerSummary[]>(loadCustomers, onSignedOut)
  const topics = useLoad<Topic[]>(loadTopics, onSignedOut)
  // Two days in the address that make no period are not asked: the fields say what is wrong.
  const cannotAsk = filters.period === 'dates' && periodProblem(filters) !== null
  const load = useCallback(async (): Promise<Answered | null> => (
    cannotAsk ? null : { ...await tab.load(statisticsQuery(filters)), tab: tab.id, filters, readAt: Date.now() }
  ), [cannotAsk, filters, tab])
  const answer = useLoad(load, onSignedOut)
  // While other figures load the last ones stay, under the words that say what they are of, so
  // that the page does not jump; not when they fail to load.
  const [last, setLast] = useState<Answered | null>(null)
  if (answer.data && answer.data !== last) setLast(answer.data)
  // The agents to choose are asked for again when figures per agent turn out to be on, or off, since. Until
  // an answer says otherwise they are taken to be on: while they are off the core answers with no agent.
  const perAgent = (answer.data ?? last)?.figuresPerAgent.on ?? true
  const loadAgents = useCallback(() => (perAgent ? statisticsAgents() : Promise.resolve([])), [perAgent])
  const agents = useLoad<StatisticsAgent[]>(loadAgents, onSignedOut)
  // The file is of the period and the filters of the address, as the figures will be once they are read.
  const asked = JSON.stringify(statisticsQuery(filters))
  const exporting = useExport(asked, onSignedOut)
  const exportFile = () => void exporting.run(async () => {
    const file = await statisticsExport(statisticsQuery(filters), locale)
    download(file.name, file.content)
  })
  const shown = cannotAsk || answer.error !== null ? null : answer.data ?? last
  const loading = !cannotAsk && answer.data === null && answer.error === null
  const notFound = t('filters.notFound')
  const namesOf = (of: StatisticsFilters | undefined, lists: Lists): FilterNames => ({
    customer: lists.customers && (lists.customers.find((c) => c.id === of?.customer)?.name ?? notFound),
    topic: lists.topics && topicName(lists.topics, of?.topic, (x) => inLocale(x.path, locale), notFound),
    agent: lists.agents && (lists.agents.find((a) => a.id === of?.agent)?.name ?? notFound),
  })
  const names = namesOf(shown?.filters, { customers: customers.data, topics: topics.data, agents: agents.data })
  const href = (change: Partial<StatisticsFilters>) => statisticsHref(tab.id, { ...filters, ...change })
  const figures = shown?.tab === tab.id ? shown.figures(href) : null
  const narrowed = Boolean(filters.customer || onlyOfTickets(filters))
  // The days the choice of two days starts from: those of the figures shown.
  const days = shown?.period ?? last?.period
  // Said by the figures shown, and kept with them: only a tab with times has hours to choose.
  const hours = shown?.tab === tab.id ? shown.hours : null

  // Paper has every tab, all read for the same question before the browser is asked to print; what the
  // page asks for when they have come is what it asked for at the start, or there is nothing to print.
  const printing = useExport(asked, onSignedOut)
  const askedNow = useRef<string | null>(asked)
  useEffect(() => {
    askedNow.current = asked
    return () => { askedNow.current = null }
  }, [asked])
  const [sheet, setSheet] = useState<Sheet | null>(null)
  const printAll = () => void printing.run(async () => {
    const wanted = () => askedNow.current === asked
    const sections = await readEveryTab(statisticsTabs, statisticsQuery(filters), wanted)
    const readAt = Date.now()
    // A name the page still waits for, or did not get, is asked for: paper says it or is not made.
    const lists: Lists = {
      customers: customers.data ?? (filters.customer ? await loadCustomers() : null),
      topics: topics.data ?? (filters.topic ? await loadTopics() : null),
      agents: agents.data ?? (filters.agent ? await statisticsAgents() : null),
    }
    if (!wanted()) throw new GivenUp()
    flushSync(() => setSheet({ sections, filters, names: namesOf(filters, lists), readAt }))
    window.print()
  })
  // The browser's own command prints the figures on the page, laid out the same.
  useEffect(() => {
    const before = () => {
      if (sheet) return
      const whole = figures && shown && namesKnown(shown.filters, names)
      flushSync(() => setSheet({
        sections: whole ? [{ tab, answer: shown }] : [], filters: shown?.filters ?? filters, names, readAt: shown?.readAt ?? 0,
      }))
    }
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
  const printed = sheet !== null
  useEffect(() => {
    if (!printed) return
    const back = () => setSheet(null)
    window.addEventListener('pointerdown', back)
    window.addEventListener('keydown', back)
    return () => {
      window.removeEventListener('pointerdown', back)
      window.removeEventListener('keydown', back)
    }
  }, [printed])

  return (
    <div className="page statistics">
      <PageHead title={t('statistics.title')}
        line={shown && t('statistics.scope', {
          period: periodWords(shown.period, locale), filters: filterWords(shown.filters, names, { t }),
        })}
        actions={
          <>
            <WaitingButton busy={exporting.busy} disabled={cannotAsk} onClick={exportFile}>{t('statistics.exportCsv')}</WaitingButton>
            <WaitingButton busy={printing.busy} disabled={cannotAsk} onClick={printAll}>{t('statistics.exportPdf')}</WaitingButton>
          </>
        } />
      <p className="visually-hidden" role="status">{exporting.busy ? t('statistics.exporting') : ''}</p>
      {/* Seen too: five tabs are a longer wait than one file. */}
      <p className={printing.busy ? 'muted' : 'visually-hidden'} role="status">{printing.busy ? t('statistics.printing') : ''}</p>
      {exporting.error !== null && (
        <p className="error" role="alert">{t('statistics.exportFailed', { reason: errorText(exporting.error) })}</p>
      )}
      {printing.error !== null && <p className="error" role="alert">{notPrintedWords(printing.error, i18n)}</p>}
      <Tabs label={t('statistics.title')} tabs={statisticsTabs.map(({ id, label }) => (
        { href: statisticsHref(id, filters), label: t(label), current: id === tab.id }))} />
      <div className="filter-row" role="group" aria-label={t('statistics.filters')}>
        <Segmented label={t('statistics.period')} value={filters.period}
          segments={statisticsPeriods.map((value) => (
            { value, label: t(`statistics.period.${value}`), disabled: value === 'dates' && filters.period !== 'dates' && !days }))}
          onChange={(period) => {
            if (period !== 'dates') go(href({ period, from: '', to: '' }))
            else if (filters.period !== 'dates' && days) go(href({ period, ...days }))
          }} />
        {filters.period === 'dates' && (
          // Days changed one after the other are one step for the browser's back.
          <PeriodDays from={filters.from} to={filters.to} onChange={(period) => replace(href(period))} />
        )}
        <CompactSelect label={t('filters.customer')} value={filters.customer} onChange={(customer) => go(href({ customer }))}>
          <option value="">{t('statistics.all')}</option>
          <CustomerOptions list={customers.data} chosen={filters.customer} unknown={notFound} />
        </CompactSelect>
        <CompactSelect label={t('filters.topic')} value={filters.topic} onChange={(topic) => go(href({ topic }))}>
          <option value="">{t('statistics.all')}</option>
          <TopicOptions list={topics.data} chosen={filters.topic} unknown={notFound} />
        </CompactSelect>
        <CompactSelect label={t('ticket.priority')} value={filters.priority}
          onChange={(value) => go(href({ priority: priorities.find((p) => p === value) ?? '' }))}>
          <option value="">{t('statistics.any')}</option>
          {priorities.map((p) => <option key={p} value={p}>{t(`priority.${p}`)}</option>)}
        </CompactSelect>
        <CompactSelect label={t('statistics.origin')} value={filters.origin}
          onChange={(value) => go(href({ origin: origins.find((o) => o === value) ?? '' }))}>
          <option value="">{t('statistics.any')}</option>
          {origins.map((o) => <option key={o} value={o}>{t(`statistics.origin.${o}`)}</option>)}
        </CompactSelect>
        {/* One of an address that no longer counts can still be taken off. */}
        {(filters.agent || Boolean(agents.data?.length)) && (
          <CompactSelect label={t('statistics.agent')} value={filters.agent} onChange={(agent) => go(href({ agent }))}>
            <option value="">{t('statistics.all')}</option>
            <AgentOptions list={agents.data} chosen={filters.agent} unknown={notFound} />
          </CompactSelect>
        )}
        {narrowed && (
          <button type="button" className="quiet" onClick={() => {
            const { period, from, to, hours } = filters
            go(statisticsHref(tab.id, { ...defaultStatisticsFilters, period, from, to, hours }))
          }}>{t('filters.reset')}</button>
        )}
      </div>
      {hours && (
        <div className="hours-row">
          {/* Without an SLA there is only the clock to count by. */}
          {hours.default_sla && (
            <Segmented label={t('statistics.hours')} value={filters.hours}
              segments={(['sla', 'clock'] as const).map((value) => ({ value, label: t(`statistics.hours.${value}`) }))}
              onChange={(choice) => { if (choice !== filters.hours) go(href({ hours: choice })) }} />
          )}
          <p>{countedHoursWords(hours, i18n)}</p>
        </div>
      )}
      <Problem error={customers.error ?? topics.error ?? agents.error} />
      <Problem error={answer.error} />
      {/* Always in the page, so that screen readers hear its words when they come; seen only while
          there are no figures to look at. */}
      <p className={figures ? 'visually-hidden' : 'muted'} role="status">{loading ? t('statistics.loading') : ''}</p>
      {figures && shown?.completeFrom && (
        <p className="notice">{t('statistics.completeFrom', { day: dayWords(shown.completeFrom, locale) })}</p>
      )}
      {answer.error instanceof Refused && filters.agent && <PerAgentAsItIs onSignedOut={onSignedOut} />}
      {figures && shown?.figuresPerAgent.since && (
        <PerAgentOn since={shown.figuresPerAgent.since} ofAgent={Boolean(shown.filters.agent)} />
      )}
      {figures && <div className="statistics-figures" aria-busy={loading}>{figures}</div>}
      {sheet && <Paper sheet={sheet} />}
    </div>
  )
}

/** What the names of the filters are found in, each null while it is not known. */
interface Lists {
  customers: CustomerSummary[] | null
  topics: Topic[] | null
  agents: StatisticsAgent[] | null
}

/**
 * Something made of what the page asks for, `asked`. A failure is told whatever the page shows when it
 * comes, and goes once the agent then asks for something else; another tab asks for the same.
 */
function useExport(asked: string, onSignedOut: () => void): Pick<Action, 'busy' | 'error' | 'run'> {
  const { busy, error, run } = useAction(onSignedOut)
  const [failure, setFailure] = useState<{ error: unknown; asked: string } | null>(null)
  if (error !== (failure?.error ?? null)) setFailure(error === null ? null : { error, asked })
  return { busy, error: failure?.asked === asked ? failure.error : null, run }
}

/** What is printed, with what its head says; of a page without figures, that it had none. */
function Paper({ sheet: { sections, filters, names, readAt } }: { sheet: Sheet }) {
  const i18n = useI18n()
  const { t, locale } = i18n
  const title = t('statistics.title')
  const ofAgent = Boolean(filters.agent)
  if (sections.length === 0) {
    return <StatisticsPaper title={title} fileTitle={title} note={t('statistics.paper.none')} ofAgent={ofAgent} sections={sections} />
  }
  const period = periodWords(sections[0].answer.period, locale)
  return (
    <StatisticsPaper title={title} fileTitle={`${title}, ${period}`} readAt={readAt} ofAgent={ofAgent} sections={sections}
      scope={t('statistics.scope', { period, filters: filterWords(filters, names, i18n) })}
      note={sections.length === 1 ? t('statistics.paper.oneTab', { tab: t(sections[0].tab.label) }) : undefined} />
  )
}

/** Why nothing was printed. */
function notPrintedWords(error: unknown, { t, errorText }: Pick<I18n, 't' | 'errorText'>): string {
  if (error instanceof GivenUp) return t('statistics.printGivenUp')
  if (error instanceof ChangedWhileRead) return t('statistics.printChanged')
  if (error instanceof TabNotRead) return t('statistics.printTabFailed', { tab: t(error.tab.label), reason: errorText(error.reason) })
  return t('statistics.printFailed', { reason: errorText(error) })
}

/** The topic's name, `unknown` when the list does not have it. */
function topicName(topics: Topic[], id: string | undefined, name: (topic: Topic) => string, unknown: string): string {
  const found = flatten(topics).find(({ topic }) => topic.id === id)
  return found ? name(found.topic) : unknown
}

/** The first and the last day of a period: asked for once the two make one, and why they do not. */
function PeriodDays({ from, to, onChange }: {
  from: string
  to: string
  onChange: (days: { from: string; to: string }) => void
}) {
  const { t } = useI18n()
  const [days, setDays] = useState({ from, to })
  const [asked, setAsked] = useState({ from, to })
  if (asked.from !== from || asked.to !== to) {
    // The address changed: show what it asks for.
    setAsked({ from, to })
    setDays({ from, to })
  }
  const problemId = useId()
  // Nothing is said against a day while it is typed; one the address asks for is as it is.
  const typing = (days.from !== from && beingTyped(days.from)) || (days.to !== to && beingTyped(days.to))
  const problem = typing ? null : periodProblem(days)
  const change = (part: Partial<typeof days>) => {
    const next = { ...days, ...part }
    setDays(next)
    if (periodProblem(next) === null) onChange(next)
  }
  return (
    <>
      <CompactDate label={t('statistics.from')} value={days.from} invalid={problem !== null}
        describedBy={problem ? problemId : undefined} onChange={(from) => change({ from })} />
      <CompactDate label={t('statistics.to')} value={days.to} invalid={problem !== null}
        describedBy={problem ? problemId : undefined} onChange={(to) => change({ to })} />
      {problem && <p id={problemId} className="error" role="alert">{t(`statistics.periodProblem.${problem}`)}</p>}
    </>
  )
}
