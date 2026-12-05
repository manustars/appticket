// The page head: every page's title, the line beside it and its actions, drawn by the shell in the
// same place above every page. A page declares them with <PageHead>, once, wherever it renders;
// the shell owns where they go. The page's own headings start at h2.
import { useContext, type ReactNode } from 'react'
import { createPortal } from 'react-dom'
import { PageHeadSlot } from './pageHeadSlot'

interface Props {
  /** The page's h1. Left out only while what it names is loading, or when it could not be loaded. */
  title?: ReactNode
  /** One line beside the title: a count, or markers of the state of what the page shows. */
  count?: ReactNode
  /** The page's own actions, at the head's other end. */
  actions?: ReactNode
  /** The way back, above the title. */
  back?: { href: string; label: string }
}

/** Whether a slot was given something to draw; `cond && <… />` that is false gives nothing. */
const given = (node: ReactNode) => node !== undefined && node !== null && node !== false && node !== ''

export function PageHead({ title, count, actions, back }: Props) {
  const slot = useContext(PageHeadSlot)
  if (!slot) return null
  return createPortal(
    <>
      {back && <a className="back" href={back.href}>{back.label}</a>}
      {(given(title) || given(count) || given(actions)) && (
        <div className="page-title">
          {given(title) && <h1>{title}</h1>}
          {given(count) && <p className="page-count">{count}</p>}
          {given(actions) && <div className="page-actions">{actions}</div>}
        </div>
      )}
    </>,
    slot,
  )
}
