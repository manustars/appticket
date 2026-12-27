// The SLAs and the installation's settings that go with them, as the administration's list and the
// page of one SLA read them.
import { getSlaSettings, listSlas } from './api/client'
import { useLoad } from './useAction'
import { usePoll } from './usePoll'

/** Both, kept current while they are shown: another agent may change them, and a customer's SLA. */
export function useSlas(onSignedOut: () => void) {
  const slas = useLoad(listSlas, onSignedOut)
  const settings = useLoad(getSlaSettings, onSignedOut)
  usePoll((ownRefresh) => Promise.all([slas.reload(ownRefresh), settings.reload(ownRefresh)]))
  return { slas, settings, error: slas.error ?? settings.error }
}
