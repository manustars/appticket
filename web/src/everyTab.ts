// What the statistics put on paper (StatisticsPaper.tsx): the figures of every tab for one question,
// all read before anything is printed. A page that lacked a tab, or whose tabs told of different days,
// would be handed to someone who cannot see it, so where that would come out nothing does.
import { Unauthorized, type StatisticsQuery } from './api/client'
import type { StatisticsTab, TabAnswer } from './statisticsTabs'

/** A tab with the figures it has on paper. */
export interface PaperSection {
  tab: Pick<StatisticsTab, 'id' | 'label'>
  answer: TabAnswer
}

/** A tab that could not be read, and why. */
export class TabNotRead extends Error {
  tab: PaperSection['tab']
  reason: unknown
  constructor(tab: PaperSection['tab'], reason: unknown) {
    super(`the tab ${tab.id} was not read`)
    this.tab = tab
    this.reason = reason
  }
}

/** What all the tabs say alike was no longer the same for the last ones read. */
export class ChangedWhileRead extends Error {}

/** The page asked for something else in the meantime. */
export class GivenUp extends Error {}

/** What `read` gives, or why it failed, as long as the page still asks for it. The end of the session is told in any case. */
export async function whileWanted<T>(wanted: () => boolean, read: () => Promise<T>): Promise<T> {
  try {
    const value = await read()
    if (wanted()) return value
  } catch (reason) {
    if (wanted() || reason instanceof Unauthorized) throw reason
  }
  throw new GivenUp()
}

/** What the head of the paper says once for every tab: two tabs that differ in it do not go together. */
const saidOnce = ({ period, figuresPerAgent }: TabAnswer) => JSON.stringify([period.from, period.to, figuresPerAgent.since ?? null])

/**
 * The figures of `tabs` for `query`, in order. One read after the other, as each can be long on a large
 * help desk: the core is never kept busier than by a page that is looked at. `wanted`: whether the page
 * still asks for them.
 */
export async function readEveryTab(tabs: readonly StatisticsTab[], query: StatisticsQuery, wanted: () => boolean): Promise<PaperSection[]> {
  const sections: PaperSection[] = []
  let hours: string | null = null
  for (const tab of tabs) {
    const answer = await whileWanted(wanted, () => tab.load(query).catch((reason: unknown) => {
      throw reason instanceof Unauthorized ? reason : new TabNotRead(tab, reason)
    }))
    if (sections.length > 0 && saidOnce(answer) !== saidOnce(sections[0].answer)) throw new ChangedWhileRead()
    if (answer.hours) {
      const counted = JSON.stringify(answer.hours)
      if (hours !== null && counted !== hours) throw new ChangedWhileRead()
      hours = counted
    }
    sections.push({ tab, answer })
  }
  return sections
}
