// Why the last change to a row of a table was refused, in a row of its own under it.
import { Problem } from './Problem'

/** Brings the refusal into view as it comes, when its row is the last one in the window. */
const showWhole = (refusal: HTMLElement | null) => refusal?.scrollIntoView({ block: 'nearest' })

/** The row, across the table's `columns`; nothing for null. */
export function RowProblem({ error, columns }: { error: unknown; columns: number }) {
  if (error === null) return null
  return (
    <tr className="row-error">
      <td colSpan={columns}><div ref={showWhole}><Problem error={error} /></div></td>
    </tr>
  )
}
