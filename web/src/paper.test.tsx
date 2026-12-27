// What the pieces of the statistics draw on paper and on the screen: on paper nothing to press and
// nothing left behind a button, with the table of every chart under it.
import type { ReactNode } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { BarCard } from './BarCard'
import { ChartCard } from './ChartCard'
import type { Catalog } from './i18n/catalog'
import { I18nContext } from './i18n/context'
import en from './i18n/locales/en.json'
import { createI18n } from './i18n/translate'
import { Instant } from './Instant'
import { PageLink } from './PageLink'
import { OnPaper } from './paper'

const english = createI18n({ locale: 'en', catalog: en as Catalog }, () => {})
const draw = (what: ReactNode, onPaper: boolean) =>
  renderToStaticMarkup(<I18nContext value={english}><OnPaper value={onPaper}>{what}</OnPaper></I18nContext>)

beforeEach(() => {
  vi.stubGlobal('navigator', { languages: [], language: '' })
})
afterEach(() => {
  vi.unstubAllGlobals()
})

const chart = (
  <ChartCard title="Over time" line="By day" slotHeading="Day" slots={[{ label: '1 Dec', name: '1 Dec 2026' }]}
    series={[{ name: 'Opened', colour: 1, values: [7] }, { name: 'Resolved', colour: 2, values: [5] }]} chart={<p>the chart</p>} />
)
const topics = (count: number) => (
  <BarCard title="By topic" line="" none={undefined} slotHeading="Topic" counted="Tickets"
    rows={Array.from({ length: count }, (_, i) => ({ name: `Topic ${i + 1}`, value: 50 - i }))} />
)
const bars = (html: string) => html.match(/class="chart-name"/g)?.length ?? 0
const rows = (html: string) => html.match(/<th scope="row">/g)?.length ?? 0

describe('on paper', () => {
  it('a chart has its legend, and its table under it, with no switch between them', () => {
    const html = draw(chart, true)
    for (const words of ['class="legend"', 'the chart', '<table', '1 Dec 2026']) expect(html).toContain(words)
    expect(html).not.toContain('<button')
  })

  it('bars that would not fit on a page are the first ones, which is said, and the table has every row', () => {
    const html = draw(topics(40), true)
    expect([bars(html), rows(html)]).toEqual([10, 40])
    expect(html).toContain('The chart draws the first 10 of 40')
  })

  it('bars that fit are all drawn, and nothing is said', () => {
    const html = draw(topics(10), true)
    expect([bars(html), rows(html)]).toEqual([10, 10])
    expect(html).not.toContain('The chart draws')
  })

  it('an instant is the exact one, and a link its words alone', () => {
    const at = '2026-12-26T10:00:00Z'
    expect(draw(<Instant at={at}>today at 11:00</Instant>, true)).toBe(`<time dateTime="${at}">${english.formatTime(at)}</time>`)
    expect(draw(<PageLink href="#/tickets/7">#7</PageLink>, true)).toBe('#7')
  })
})

describe('on the screen', () => {
  it('a chart is shown without its table, which its button switches to', () => {
    const html = draw(chart, false)
    expect(html).toContain('<button')
    expect(html).toContain('the chart')
    expect(html).not.toContain('<table')
  })

  it('an instant is pressed for the exact one, and a link leads where it says', () => {
    expect(draw(<Instant at="2026-12-26T10:00:00Z">today at 11:00</Instant>, false)).toContain('<button')
    expect(draw(<PageLink href="#/tickets/7">#7</PageLink>, false)).toBe('<a href="#/tickets/7">#7</a>')
  })
})
