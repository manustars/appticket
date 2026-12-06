// How a remote session reads (ADR 0014), the same in the ticket's history, on the asset's page and
// in Administration.
import type { RemoteSession } from './api/client'
import type { I18n } from './i18n/translate'

/**
 * When a remote session ended, by the add-on's call or at its link's end, or that it is open until
 * its link's end, `linkEndsAt`.
 */
export function remoteSessionEnd(
  { t, formatTime }: Pick<I18n, 't' | 'formatTime'>,
  session: Pick<RemoteSession, 'ended_at' | 'ended_by'>,
  linkEndsAt: string,
): string {
  if (session.ended_at) {
    return t(session.ended_by === 'link_end' ? 'remoteSessions.endedAtLinkEnd' : 'remoteSessions.ended',
      { time: formatTime(session.ended_at) })
  }
  return t('remoteSessions.openUntil', { time: formatTime(linkEndsAt) })
}
