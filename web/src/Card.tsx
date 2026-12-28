// A card: what a page groups together, on the surface, with a hairline border, the cards' radius
// and the one soft shadow under it (.card in index.css). A page is drawn as cards; a table that is
// a card's child scrolls inside it when the window is narrower than the table.
import { useId, type ReactNode, type Ref } from 'react'
import { useOnPaper } from './paper'

interface Props {
  /** The card's heading, an h2 that names the card's section. Without it, or a label, the card is a plain box. */
  title?: ReactNode
  /**
   * Without a title, the name of the card's section for a screen reader, where the card starts with
   * something else than its heading: an inbox message, which starts with its sender.
   */
  label?: string
  /** What the card says of its subject in a few words, under the heading; only with a title. */
  line?: ReactNode
  /** What can be done from the heading, or is said beside it, at its other end; only with a title. */
  actions?: ReactNode
  /** A class of the screen's own, beside the card's. */
  className?: string
  /** The card's section, only with a title: given, the keyboard can be sent to it when what it was on goes away. */
  ref?: Ref<HTMLElement>
  /** Whether the card scrolls by itself, only with a title: it takes the focus then, for the keyboard to scroll it. */
  scrolls?: boolean
  children: ReactNode
}

export function Card({ title, label, line, actions, className, ref, scrolls = false, children }: Props) {
  const id = useId()
  // On paper it stands under the name of its tab.
  const Heading = useOnPaper() ? 'h3' : 'h2'
  const classes = className ? `card ${className}` : 'card'
  if (title === undefined) {
    return label ? <section className={classes} aria-label={label}>{children}</section> : <div className={classes}>{children}</div>
  }
  return (
    <section className={classes} aria-labelledby={id} ref={ref} tabIndex={scrolls ? 0 : ref ? -1 : undefined}>
      {actions
        ? <div className="card-head"><Heading id={id}>{title}</Heading><div>{actions}</div></div>
        : <Heading id={id}>{title}</Heading>}
      {line && <p className="card-line">{line}</p>}
      {children}
    </section>
  )
}
