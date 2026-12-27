// The first rows of a long table in a card, and the button under it that shows the others.
import { useState, type ReactNode } from 'react'
import { useI18n } from './i18n/context'

const FIRST = 10

/** `all`: what the button that shows every row says, and `first` the one that goes back to the first. `more`: the button, none for a table that is short. */
export function useFirstRows<Row>(
  rows: Row[],
  all: 'statistics.sla.allCustomers' | 'statistics.sla.allNow' | 'statistics.sla.allMissed' | 'statistics.times.allTopics'
    | 'statistics.customers.allRequesters' | 'statistics.customers.allAssets' | 'statistics.team.allAgents',
  first: 'statistics.firstRows' | 'statistics.firstRowsFeminine' = 'statistics.firstRows',
): { shown: Row[]; more: ReactNode } {
  const { t } = useI18n()
  const [open, setOpen] = useState(false)
  if (rows.length <= FIRST) return { shown: rows, more: null }
  return {
    shown: open ? rows : rows.slice(0, FIRST),
    more: (
      <button type="button" className="quiet" aria-expanded={open} onClick={() => setOpen(!open)}>
        {open ? t(first, { count: FIRST }) : t(all, { count: rows.length })}
      </button>
    ),
  }
}
