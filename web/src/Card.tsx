// A card: what a page groups together, on the surface, with a hairline border, the cards' radius
// and the one soft shadow under it (.card in index.css). A page is drawn as cards; a table that is
// a card's child scrolls inside it when the window is narrower than the table.
import { useId, type ReactNode } from 'react'

interface Props {
  /** The card's heading, an h2 that names the card's section. Without it the card is a plain box. */
  title?: ReactNode
  /** What the card says of its subject in a few words, under the heading; only with a title. */
  line?: ReactNode
  /** What can be done from the heading, at its other end; only with a title. */
  actions?: ReactNode
  /** A class of the screen's own, beside the card's. */
  className?: string
  children: ReactNode
}

export function Card({ title, line, actions, className, children }: Props) {
  const id = useId()
  const classes = className ? `card ${className}` : 'card'
  if (title === undefined) return <div className={classes}>{children}</div>
  return (
    <section className={classes} aria-labelledby={id}>
      {actions
        ? <div className="card-head"><h2 id={id}>{title}</h2><div>{actions}</div></div>
        : <h2 id={id}>{title}</h2>}
      {line && <p className="card-line">{line}</p>}
      {children}
    </section>
  )
}
