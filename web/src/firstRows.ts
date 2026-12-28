// The first rows of a long list of the statistics: which show, on the page and on paper, and the line that
// says on paper what is left out. The page's button is in useFirstRows.tsx.
import type { I18n } from './i18n/translate'

/** How many rows show at first. */
export const FIRST = 10

/** The rows that show: the first ones, or all where the page's button opened them, which paper does not go by. */
export const firstRows = <Row>(rows: Row[], { open, onPaper }: { open: boolean; onPaper: boolean }): Row[] =>
  (open && !onPaper ? rows : rows.slice(0, FIRST))

/** Where the tickets are, for a list of them: in the CSV export of the page, or in the CSV file of a report for a customer. */
export type TicketsIn = 'page' | 'report'

/**
 * The line under a list on paper: how many rows it `shown`, `of` how many there are, or null where it has
 * them all. Under a list of `tickets` also where they are. The file has those opened in the period, while the list
 * can have older ones, so the line says which.
 */
export function cutWords({ shown, of, tickets }: { shown: number; of: number; tickets?: TicketsIn }, { t, formatNumber }: Pick<I18n, 't' | 'formatNumber'>): string | null {
  if (of <= shown) return null
  const counts = { shown: formatNumber(shown), of: formatNumber(of) }
  if (!tickets) return t('statistics.paper.cut', counts)
  return t(tickets === 'report' ? 'statistics.paper.cutTicketsInReport' : 'statistics.paper.cutTickets', counts)
}
