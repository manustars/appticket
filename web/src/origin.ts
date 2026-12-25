// How a ticket came to be, in words that go after when it was opened, on its page.
import type { TicketDetail } from './api/client'
import { addonName } from './addon'
import type { I18n } from './i18n/translate'

/** The words for the ticket's origin; the add-on that opened it is called by its name. */
export function originWords(
  ticket: Pick<TicketDetail, 'origin' | 'opened_by_addon' | 'opened_by_addon_display_name'>,
  t: I18n['t'],
): string {
  if (ticket.origin === 'addon') {
    // The core names the add-on on every ticket from one; only the type allows none.
    return t('ticket.origin.addon', { addon: addonName(ticket.opened_by_addon ?? '', ticket.opened_by_addon_display_name) })
  }
  return t(`ticket.origin.${ticket.origin}`)
}
