// The first rows of a long list in a card, and what stands under it: on the page the button that shows the
// others; on paper, where there is no button, how many are left out (firstRows.ts).
import { useState, type ReactNode } from 'react'
import { useCustomerReport } from './customerReport'
import { cutWords, FIRST, firstRows } from './firstRows'
import { useI18n } from './i18n/context'
import { useOnPaper } from './paper'

/**
 * `all`: what the button that shows every row says, and `first` the one that goes back to the first. `of`:
 * how many there are, where the core gives only the first of them as `rows`. `ofTickets`: whether each row
 * is of a ticket. `more`: what stands under the rows, nothing where they all show at first.
 */
export function useFirstRows<Row>(
  rows: Row[],
  all: 'statistics.sla.allCustomers' | 'statistics.sla.allNow' | 'statistics.sla.allMissed' | 'statistics.times.allTopics'
    | 'statistics.customers.allRequesters' | 'statistics.customers.allAssets' | 'statistics.team.allAgents',
  { first = 'statistics.firstRows', of = rows.length, ofTickets = false }: {
    first?: 'statistics.firstRows' | 'statistics.firstRowsFeminine'
    of?: number
    ofTickets?: boolean
  } = {},
): { shown: Row[]; more: ReactNode } {
  const i18n = useI18n()
  const { t } = i18n
  const [open, setOpen] = useState(false)
  const onPaper = useOnPaper()
  const report = useCustomerReport()
  const shown = firstRows(rows, { open, onPaper })
  if (onPaper) {
    const cut = cutWords({ shown: shown.length, of, tickets: ofTickets ? (report ? 'report' : 'page') : undefined }, i18n)
    return { shown, more: cut && <p className="hint">{cut}</p> }
  }
  if (rows.length <= FIRST) return { shown, more: null }
  return {
    shown,
    more: (
      <button type="button" className="quiet" aria-expanded={open} onClick={() => setOpen(!open)}>
        {open ? t(first, { count: FIRST }) : t(all, { count: rows.length })}
      </button>
    ),
  }
}
