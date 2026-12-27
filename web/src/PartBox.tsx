// A part of what was counted in the period, in its box: the share it is, how many of how many, and how
// that changed.
import type { ReactNode } from 'react'
import { CountBox } from './CountBox'
import { Change } from './FigureBox'
import { useI18n } from './i18n/context'
import { percentWords, shareChangeWords } from './statisticsWords'

type Part = Omit<Parameters<typeof shareChangeWords>[0], 'before'>

/** `how`: how many of how many, or that there is none; `noneBefore`: what says there was none before. */
export function PartBox({ label, part, before, how, noneBefore }: {
  label: string
  part: Part
  before: Part
  how: ReactNode
  noneBefore: Parameters<typeof shareChangeWords>[2]
}) {
  const i18n = useI18n()
  return (
    <CountBox label={label} value={percentWords(part, i18n)} empty={part.of === 0}
      line={<>{how}<br /><Change {...shareChangeWords({ ...part, before }, i18n, noneBefore)} /></>} />
  )
}
