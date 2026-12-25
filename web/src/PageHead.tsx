// The page head: every page's title, the line under it, the way back above it and its actions, drawn
// in the same place on every page: by the shell under the bar, and on the bench by the bench above
// the open ticket (Bench.tsx). A page declares them with <PageHead>, once, wherever it renders;
// the shell, or the bench, owns where they go. Only one PageHead may be mounted at a time: two
// would both be drawn into the shell's slot. The page's own headings start at h2.
import { useContext, type ReactNode } from 'react'
import { createPortal } from 'react-dom'
import { useI18n } from './i18n/context'
import { PageHeadSlot } from './pageHeadSlot'

interface Props {
  /** The page's h1. Left out only while what it names is loading, or when it could not be loaded. */
  title?: ReactNode
  /**
   * The one line under the title: the page's count line (the asset list's count goes here), the
   * markers that sat beside its title before, both (a customer's markers, then its counts), or
   * what the section holds in a few words (Services). Null or false draw nothing.
   */
  line?: ReactNode
  /** What the page's subject is of, on a line above the title: the open ticket's number and customer. */
  above?: ReactNode
  /** The page's own actions, at the head's other end. Null or false draw nothing. */
  actions?: ReactNode
  /**
   * The way back, above the title: one link, or the steps of a breadcrumb, the widest first, drawn
   * as links between slashes.
   */
  back?: Step | Step[]
}

interface Step {
  href: string
  label: string
}

/** Whether a part was given something to draw; `cond && <… />` that is false gives nothing. */
const given = (node: ReactNode) => node !== undefined && node !== null && node !== false && node !== ''

export function PageHead({ title, above, line, actions, back }: Props) {
  const { t } = useI18n()
  const slot = useContext(PageHeadSlot)
  if (!slot) return null
  return createPortal(
    <>
      {Array.isArray(back) ? (
        <nav className="back trail" aria-label={t('pageHead.trail')}>
          {back.map((step, i) => (
            <span key={step.href}>
              {i > 0 && <span className="muted" aria-hidden="true"> / </span>}
              <a href={step.href}>{step.label}</a>
            </span>
          ))}
        </nav>
      ) : back && <a className="back" href={back.href}>{back.label}</a>}
      {given(above) && <p className="page-above">{above}</p>}
      {(given(title) || given(line) || given(actions)) && (
        <div className="page-title">
          {given(title) && <h1>{title}</h1>}
          {given(line) && <p className="page-line">{line}</p>}
          {given(actions) && <div className="page-actions">{actions}</div>}
        </div>
      )}
    </>,
    slot,
  )
}
