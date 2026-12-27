// What the statistics put on paper: every tab, read before anything is printed, or nothing.
import { describe, expect, it } from 'vitest'
import { Unauthorized } from './api/client'
import { ChangedWhileRead, GivenUp, namesKnown, readEveryTab, TabNotRead } from './everyTab'
import type { StatisticsTab, TabAnswer } from './statisticsTabs'
import { defaultStatisticsFilters } from './route'

const answer = (change: Partial<TabAnswer> = {}): TabAnswer => ({
  period: { from: '2026-11-27', to: '2026-12-26' },
  completeFrom: null,
  figuresPerAgent: { on: false, since: null },
  hours: null,
  figures: () => null,
  ...change,
})

const tab = (id: string, load: StatisticsTab['load']): StatisticsTab => ({ id, label: 'statistics.overview', load })
const always = () => true

describe('reading every tab for paper', () => {
  it('asks each the same, one after the other, and keeps their order', async () => {
    const asked: string[] = []
    let reading = 0
    const tabs = ['overview', 'sla', 'team'].map((id) => tab(id, async (query) => {
      reading += 1
      expect(reading).toBe(1)
      await Promise.resolve()
      asked.push(`${id} ${query.customer}`)
      reading -= 1
      return answer()
    }))
    const sections = await readEveryTab(tabs, { customer: 'c1' }, always)
    expect(sections.map(({ tab: { id } }) => id)).toEqual(['overview', 'sla', 'team'])
    expect(asked).toEqual(['overview c1', 'sla c1', 'team c1'])
  })

  it('gives nothing when one fails, and says which and why', async () => {
    const reason = new Error('no answer')
    const tabs = [tab('overview', async () => answer()), tab('sla', async () => { throw reason })]
    const failure = await readEveryTab(tabs, {}, always).catch((error: unknown) => error)
    expect(failure).toBeInstanceOf(TabNotRead)
    expect((failure as TabNotRead).tab.id).toBe('sla')
    expect((failure as TabNotRead).reason).toBe(reason)
  })

  it('leaves the end of the session as it is, for the page to sign out', async () => {
    const tabs = [tab('overview', async () => { throw new Unauthorized() })]
    await expect(readEveryTab(tabs, {}, always)).rejects.toBeInstanceOf(Unauthorized)
  })

  it.each([
    ['the day went by', answer({ period: { from: '2026-11-28', to: '2026-12-27' } })],
    ['figures per agent were turned on', answer({ figuresPerAgent: { on: true, since: '2026-12-26T10:00:00Z' } })],
  ])('gives nothing when %s between two reads', async (_, other) => {
    const tabs = [tab('overview', async () => answer()), tab('team', async () => other)]
    await expect(readEveryTab(tabs, {}, always)).rejects.toBeInstanceOf(ChangedWhileRead)
  })

  it('gives nothing when the hours changed, among the tabs that count times', async () => {
    const hours = { counted: 'sla' } as unknown as TabAnswer['hours']
    const others = { counted: 'clock' } as unknown as TabAnswer['hours']
    const of = (...all: TabAnswer['hours'][]) => all.map((h, i) => tab(`${i}`, async () => answer({ hours: h })))
    await expect(readEveryTab(of(hours, null, hours), {}, always)).resolves.toHaveLength(3)
    await expect(readEveryTab(of(hours, null, others), {}, always)).rejects.toBeInstanceOf(ChangedWhileRead)
  })

  it('stops, and asks the core for nothing more, once the page asks for something else', async () => {
    let wanted = true
    const tabs = [
      tab('overview', async () => { wanted = false; return answer() }),
      tab('sla', async () => { throw new Error('asked for') }),
    ]
    await expect(readEveryTab(tabs, {}, () => wanted)).rejects.toBeInstanceOf(GivenUp)
    // Also when what it asked for last fails.
    wanted = true
    const failing = [tab('overview', async () => { wanted = false; throw new Error('no answer') })]
    await expect(readEveryTab(failing, {}, () => wanted)).rejects.toBeInstanceOf(GivenUp)
  })
})

describe('the names of the filters in force', () => {
  const none = { customer: null, topic: null, agent: null }

  it('are known where none is needed', () => {
    expect(namesKnown({ ...defaultStatisticsFilters, priority: 'high' }, none)).toBe(true)
  })

  it.each(['customer', 'topic', 'agent'] as const)('are not while that of the %s is not', (filter) => {
    const filters = { ...defaultStatisticsFilters, [filter]: 'x' }
    expect(namesKnown(filters, none)).toBe(false)
    expect(namesKnown(filters, { ...none, [filter]: 'Brightfield' })).toBe(true)
  })
})
