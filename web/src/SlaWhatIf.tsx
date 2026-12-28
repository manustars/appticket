// The card beside the form of an SLA (SlaEditor.tsx): how the deadlines the SLA gave in the last 90 days
// went, and how they would have gone with the values in the form, before they are saved. The core
// counts both; the words are in whatIfWords.ts.
import { useEffect, useLayoutEffect, useRef, useState, type RefObject } from 'react'
import { Refused, type SlaContent, type SlaWhatIf, type SlaWhatIfShares, type StatisticsShare } from './api/client'
import { Card } from './Card'
import { Change } from './FigureBox'
import { useI18n } from './i18n/context'
import { MeasureBar } from './MeasureBar'
import { WaitingButton } from './WaitingButton'
import { anyEnded, asMany, cellWords, changeOf, timeRefused, unlike, whatIfSentence } from './whatIfWords'
import { metWords, percentWords } from './statisticsWords'
import { useSlaWhatIf } from './useSlaWhatIf'

/** The card of an SLA to make, which has no deadline to tell of yet. */
export function WhatIfOfNew() {
  const { t } = useI18n()
  return <Card className="sla-what-if" title={t('slaWhatIf.title')}><p className="hint">{t('slaWhatIf.ofNew')}</p></Card>
}

export function SlaWhatIfCard({ id, version, content, changed, onSignedOut }: {
  /** The SLA, and its latest version. */
  id: string
  version: string
  /** What the form says; null while something of it is to be put right. */
  content: SlaContent | null
  /** Whether it says something else than the SLA. */
  changed: boolean
  onSignedOut: () => void
}) {
  const i18n = useI18n()
  const { t, errorText } = i18n
  const { data, error, behind, again, ask } = useSlaWhatIf(id, version, content, onSignedOut)
  const card = useRef<HTMLElement>(null)
  const scrolls = useScrolls(card)
  const shown = content && data
  // The form says a refusal beside its field only once it is saved.
  const refused = error instanceof Refused ? timeRefused(error.field, i18n) : ''
  const failed = content !== null && error !== null
  // Asking again helps unless the core refused the values themselves, or the agent.
  const retry = failed && !(error instanceof Refused && error.status < 500)
  const button = retry || again
  const pressed = useRef(false)
  useEffect(() => {
    if (button || !pressed.current) return
    // The button has gone with the answer: the keyboard that was on it goes on from the card.
    pressed.current = false
    if (document.activeElement === document.body) card.current?.focus()
  }, [button])
  // Said as the answer comes, not at each key pressed.
  const said = content === null ? t('slaWhatIf.notReady')
    : behind ? t('slaWhatIf.asking')
      : data && !anyEnded(data) ? t('slaWhatIf.none') : ''
  return (
    <Card className="sla-what-if" ref={card} scrolls={scrolls} title={t('slaWhatIf.title')} line={t('slaWhatIf.line')}>
      <p className={said ? 'hint' : 'visually-hidden'} role="status">
        {said || (shown && whatIfSentence(shown, i18n))}
      </p>
      {failed && <p className="error" role="alert">{refused && `${refused}: `}{errorText(error)}</p>}
      {/* It stays while the core is asked again, for the keyboard to stay on it. */}
      {button && (
        <WaitingButton busy={again} onClick={() => {
          pressed.current = true
          ask()
        }}>{t('slaWhatIf.again')}</WaitingButton>
      )}
      {shown && anyEnded(shown) && <Figures whatIf={shown} behind={behind} />}
      {shown && !changed && !behind && unlike(shown) && <p className="hint">{t('slaWhatIf.sameValues')}</p>}
      {shown && !changed && anyEnded(shown) && <p className="hint">{t('slaWhatIf.unsaved')}</p>}
    </Card>
  )
}

/** Whether what is in the element is higher than it, as it is drawn now. */
function useScrolls(element: RefObject<HTMLElement | null>): boolean {
  const [scrolls, setScrolls] = useState(false)
  // After each time it is drawn, and as the window changes.
  useLayoutEffect(() => {
    const measure = () => {
      const { current } = element
      if (current) setScrolls(current.scrollHeight > current.clientHeight)
    }
    measure()
    window.addEventListener('resize', measure)
    return () => window.removeEventListener('resize', measure)
  })
  return scrolls
}

function Figures({ whatIf, behind }: { whatIf: SlaWhatIf; behind: boolean }) {
  const i18n = useI18n()
  const { t, formatNumber } = i18n
  const { first_response: first, solution, to_respect_percent: toRespect, by_earlier_versions: earlier } = whatIf
  return (
    <div className="what-if-figures" aria-busy={behind}>
      <Kind name={t('statistics.sla.firstResponses')} shares={first} toRespect={toRespect} />
      <Kind name={t('statistics.sla.solutions')} shares={solution} toRespect={toRespect} />
      <p className="hint">{t('statistics.sla.toRespect', { share: `${formatNumber(toRespect)}%` })}</p>
      <div>
        <div className="table-scroll">
          <table className="share-table">
            <caption className="visually-hidden">{t('slaWhatIf.byPriority')}</caption>
            <thead>
              <tr>
                <th scope="col">{t('ticket.priority')}</th>
                <th scope="col">{t('statistics.sla.firstResponse')}</th>
                <th scope="col">{t('statistics.sla.solution')}</th>
              </tr>
            </thead>
            <tbody>
              {whatIf.by_priority.map((of) => (
                <tr key={of.priority}>
                  <th scope="row">{t(`priority.${of.priority}`)}</th>
                  <Cell shares={of.first_response} />
                  <Cell shares={of.solution} />
                </tr>
              ))}
            </tbody>
          </table>
        </div>
        <p className="hint">{t('slaWhatIf.priorityHint')}</p>
      </div>
      {earlier > 0 && <p className="hint">{t('slaWhatIf.earlier', { count: earlier })}</p>}
      {!asMany(whatIf) && <p className="hint">{t('slaWhatIf.otherCount')}</p>}
    </div>
  )
}

/** The deadlines of a kind: the share met as it was, the one with the values in the form, and which is better. */
function Kind({ name, shares, toRespect }: { name: string; shares: SlaWhatIfShares; toRespect: number }) {
  const { t } = useI18n()
  const change = changeOf(shares)
  return (
    <div className="what-if-kind">
      <h3>{name}</h3>
      <dl>
        <Line name={t('slaWhatIf.was')} share={shares.was} toRespect={toRespect} />
        <Line name={t('slaWhatIf.wouldBe')} share={shares.would_be} toRespect={toRespect} className="would-be" />
      </dl>
      {change && <p><Change arrow={change.arrow} words={t(change.words)} /></p>}
    </div>
  )
}

function Line({ name, share, toRespect, className }: {
  name: string
  share: StatisticsShare
  toRespect: number
  className?: string
}) {
  const i18n = useI18n()
  return (
    <div className={className}>
      <dt>{name}</dt>
      <dd>
        <MeasureBar fill={(share.percent ?? 0) / 100} mark={toRespect / 100} />
        <strong>{percentWords(share, i18n)}</strong>
        <span className="chart-note">
          {share.of === 0 ? i18n.t('statistics.sla.noneEnded') : metWords(share, i18n)}
        </span>
      </dd>
    </div>
  )
}

/** The two shares of a priority: "90% → 80%". */
function Cell({ shares }: { shares: SlaWhatIfShares }) {
  const i18n = useI18n()
  const { was, would_be: wouldBe } = shares
  return (
    <td>
      <span aria-hidden="true">{percentWords(was, i18n)} → <strong>{percentWords(wouldBe, i18n)}</strong></span>
      <span className="visually-hidden">{cellWords(shares, i18n)}</span>
    </td>
  )
}
