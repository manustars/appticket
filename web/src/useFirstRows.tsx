// The first rows of a long table in a card, and the button under it that shows the others; on paper,
// where there is no button, all of them.
import { useState, type ReactNode } from 'react'
import { useI18n } from './i18n/context'
import { useOnPaper } from './paper'

export const firstRows = 10

/** `all`: what the button that shows every row says, and `first` the one that goes back to the first. `more`: the button, none for a table that is short. */
export function useFirstRows<Row>(
  rows: Row[],
  all: 'statistics.sla.allCustomers' | 'statistics.sla.allNow' | 'statistics.sla.allMissed' | 'statistics.times.allTopics'
    | 'statistics.customers.allRequesters' | 'statistics.customers.allAssets' | 'statistics.team.allAgents',
  first: 'statistics.firstRows' | 'statistics.firstRowsFeminine' = 'statistics.firstRows',
): { shown: Row[]; more: ReactNode } {
  const { t } = useI18n()
  const [open, setOpen] = useState(false)
  const onPaper = useOnPaper()
  if (onPaper || rows.length <= firstRows) return { shown: rows, more: null }
  return {
    shown: open ? rows : rows.slice(0, firstRows),
    more: (
      <button type="button" className="quiet" aria-expanded={open} onClick={() => setOpen(!open)}>
        {open ? t(first, { count: firstRows }) : t(all, { count: rows.length })}
      </button>
    ),
  }
}
