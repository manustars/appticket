import { useSyncExternalStore } from 'react'

/** The window is too narrow for the queue and the ticket side by side (index.css). */
const narrowWindow = '(width < 900px)'

/** The asset list shows each asset and its state alone (.asset-table in index.css). */
const narrowTable = '(width < 560px)'

/** Whether one column of the bench shows at a time, now. */
export const isNarrow = () => window.matchMedia(narrowWindow).matches

const onChangeOf = (query: string) => (onChange: () => void) => {
  const media = window.matchMedia(query)
  media.addEventListener('change', onChange)
  return () => media.removeEventListener('change', onChange)
}
const onNarrowChange = onChangeOf(narrowWindow)
const onTableChange = onChangeOf(narrowTable)

/** Whether one column of the bench shows at a time. */
export const useNarrow = (): boolean => useSyncExternalStore(onNarrowChange, isNarrow)

/** Whether the asset list leaves out what the add-ons say, with every column after the state. */
export const useStatesAlone = (): boolean =>
  useSyncExternalStore(onTableChange, () => window.matchMedia(narrowTable).matches)
