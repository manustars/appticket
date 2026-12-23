import type { TicketDetail } from './api/client'
import { useI18n } from './i18n/context'
import { ticketHref } from './route'

/**
 * The closed ticket a message was on when it opened a ticket, or that a message waiting in the inbox
 * answers, or a ticket that follows a closed one: a link to it, or its number alone when its
 * customer is outside the agent's customer access, for which it does not exist.
 */
export function FollowedTicket({ followed }: { followed: NonNullable<TicketDetail['follows']> }) {
  const { t } = useI18n()
  return followed.title != null
    ? <a href={ticketHref(followed.number)}><span className="number">#{followed.number}</span> {followed.title}</a>
    : <span><span className="number">#{followed.number}</span> <span className="muted">{t('ticket.followsOutsideAccess')}</span></span>
}
