// The words of the what-if of the SLA editor (SlaWhatIf.tsx): how a share of deadlines met would have
// changed, and all of it in a sentence for a screen reader. The figures are the core's.
import type { SlaWhatIf, SlaWhatIfShares, StatisticsShare } from './api/client'
import type { PlainKey } from './i18n/catalog'
import type { I18n } from './i18n/translate'
import { timeKinds } from './slaDraft'
import { priorities } from './slaWords'
import { percentWords, shareWords } from './statisticsWords'

type Numbers = Pick<I18n, 't' | 'formatNumber'>

/** What changes in a share: an arrow, if it does, and the words that say it; null where there is none to compare. */
export function changeOf({ was, would_be: wouldBe }: SlaWhatIfShares): { arrow: '▲' | '▼' | null; words: PlainKey } | null {
  if (was.of === 0 || wouldBe.of === 0) return null
  // The shares themselves, not as they are rounded: two that differ may read the same.
  const change = wouldBe.met * was.of - was.met * wouldBe.of
  if (change === 0) return { arrow: null, words: 'slaWhatIf.same' }
  return change > 0 ? { arrow: '▲', words: 'slaWhatIf.better' } : { arrow: '▼', words: 'slaWhatIf.worse' }
}

/** Whether a deadline counts anywhere, as it was or as it would have been. */
export const anyEnded = ({ first_response: first, solution }: SlaWhatIf): boolean =>
  [first, solution].some(({ was, would_be: wouldBe }) => was.of > 0 || wouldBe.of > 0)

/** Whether as many deadlines would have counted as did. */
export const asMany = ({ first_response: first, solution }: SlaWhatIf): boolean =>
  [first, solution].every(({ was, would_be: wouldBe }) => was.of === wouldBe.of)

/** Whether any share would have been another than it was. */
export const unlike = ({ by_priority: priorities }: SlaWhatIf): boolean =>
  priorities.some((of) => [of.first_response, of.solution].some(({ was, would_be: wouldBe }) =>
    was.met !== wouldBe.met || was.of !== wouldBe.of))

/** A share in the middle of a sentence, also where there is none. */
const inWords = (i18n: Numbers) => (share: StatisticsShare, words: typeof shareWords) =>
  share.of === 0 ? i18n.t('slaWhatIf.noDeadline') : words(share, i18n)

/** The two shares in a sentence each: "First responses in time: 90% (9 of 10), with these values 80% (8 of 10)." */
export function whatIfSentence({ first_response: first, solution }: SlaWhatIf, i18n: Numbers): string {
  const { t } = i18n
  const said = inWords(i18n)
  return ([['statistics.sla.firstResponses', first], ['statistics.sla.solutions', solution]] as const)
    .map(([name, { was, would_be: wouldBe }]) =>
      t('slaWhatIf.sentence', { name: t(name), was: said(was, shareWords), wouldBe: said(wouldBe, shareWords) }))
    .join(' ')
}

/** Which time a refused draft is refused for, as the form names it; '' when it is not for one. */
export function timeRefused(field: string | null, { t }: Pick<I18n, 't'>): string {
  const [part, of, which] = field?.split('.') ?? []
  const priority = priorities.find((p) => p === of)
  const kind = timeKinds.find((k) => k === which)
  if (part !== 'times' || !priority || !kind) return ''
  return t('slaEditor.fieldOf', {
    priority: t(`priority.${priority}`), field: t(kind === 'solution' ? 'slaEditor.solution' : 'slaEditor.firstResponse'),
  })
}

/** A cell by priority for a screen reader, which would not say the arrow between the two figures. */
export const cellWords = ({ was, would_be: wouldBe }: SlaWhatIfShares, i18n: Numbers): string => {
  const said = inWords(i18n)
  return i18n.t('slaWhatIf.cell', { was: said(was, percentWords), wouldBe: said(wouldBe, percentWords) })
}
