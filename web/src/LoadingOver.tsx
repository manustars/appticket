// What a list says while the rows of other filters load, over the table of those it had, dimmed
// meanwhile (.loading-over in index.css); on a line of its own while there is no table. It stands
// right before the table's .table-scroll, whose aria-busy says the rows are the last ones.

/** `words` is empty when nothing loads: the element stays in the page, so that screen readers hear them when they come. */
export function LoadingOver({ table, words }: { table: boolean; words: string }) {
  return (
    <p className={table ? 'loading-over' : 'muted loading-line'} role="status">
      {words && <span>{words}</span>}
    </p>
  )
}
