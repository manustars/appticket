// A card: what a page groups together, on the surface, with a hairline border, the cards' radius
// and the one soft shadow under it (.card in index.css). A page is drawn as cards; a table that is
// a card's child scrolls inside it when the window is narrower than the table.
import { useId, type ReactNode } from 'react'

interface Props {
  /** The card's heading, an h2 that names the card's section. Without it the card is a plain box. */
  title?: ReactNode
  /** A class of the screen's own, beside the card's. */
  className?: string
  children: ReactNode
}

export function Card({ title, className, children }: Props) {
  const id = useId()
  const classes = className ? `card ${className}` : 'card'
  if (title === undefined) return <div className={classes}>{children}</div>
  return (
    <section className={classes} aria-labelledby={id}>
      <h2 id={id}>{title}</h2>
      {children}
    </section>
  )
}
