// The open ticket's conversation (.talk in index.css): each thing written on it, with who wrote it,
// what they are and when beside it, and its changes as quiet lines between them.
import type { ReactNode } from 'react'
import { addonName } from './addon'
import type { TicketChange, TicketDetail, TimelineEntry } from './api/client'
import { Avatar } from './Avatar'
import { changeWords, conversationOf, writtenByRequester, type ShownChange } from './talk'
import { shortTime } from './dates'
import { useI18n } from './i18n/context'
import { Instant } from './Instant'
import { breakAfterAt } from './people'
import { remoteSessionEnd } from './remoteSession'
import { assetHref } from './route'
import { useSession } from './session'
import { Tag } from './Tag'

export function Conversation({ ticket, history, now }: {
  ticket: TicketDetail
  /** The ticket's history, newest first, as far as it could be read. */
  history: readonly TicketChange[]
  /** The instant by which a short time is today's or not. */
  now: number
}) {
  const { t } = useI18n()
  return (
    <div className="talk">
      {ticket.timeline.length === 0 && <p className="empty">{t('ticket.emptyTimeline')}</p>}
      {/* Its marks are taken away by the style, and the role with them in some browsers. */}
      <ol role="list">
        {conversationOf(ticket.timeline, history).map((item, i) => item.kind === 'change'
          // Two changes can have one instant, as those an upgrade found recorded: their place tells them apart.
          ? <Change key={`change-${item.at}-${i}`} change={item.change} now={now} />
          : <Entry key={`${item.entry.kind}-${item.entry.id}`} entry={item.entry} requester={ticket.requester} now={now} />)}
      </ol>
    </div>
  )
}

/** A change of the ticket, in one quiet line: what it did and when. */
function Change({ change, now }: { change: ShownChange; now: number }) {
  const { t, locale } = useI18n()
  return (
    <li className="talk-change">
      {changeWords(change.change, t)}{' '}
      <Instant at={change.at}>{shortTime(change.at, now, locale)}</Instant>
    </li>
  )
}

/** What is written on a ticket, beside who wrote it, what they are and when. */
function Written({ look, who, address, role, at, now, children }: {
  /** How it is drawn (.talk-entry in index.css): never the only thing that says what it is. */
  look: 'received' | 'reply' | 'note' | 'announcement' | 'remote-session'
  who: string
  /** The address it was written from, where the name does not say it. */
  address?: string
  role?: string
  at: string
  now: number
  children: ReactNode
}) {
  const { locale } = useI18n()
  return (
    <li className={`talk-entry ${look}`}>
      <Avatar name={who} />
      <div className="talk-who">
        <strong>{breakAfterAt(who)}</strong>
        {address && <span>{breakAfterAt(address)}</span>}
        {role && <span>{role}</span>}
        <Instant at={at}>{shortTime(at, now, locale)}</Instant>
      </div>
      <div className="talk-what">{children}</div>
    </li>
  )
}

function Entry({ entry, requester, now }: {
  entry: TimelineEntry
  requester: TicketDetail['requester']
  now: number
}) {
  const { t, rich, formatTime } = useI18n()
  const { allCustomers } = useSession()
  if (entry.kind === 'note') {
    return (
      <Written look="note" now={now} at={entry.created_at}
        who={entry.by_addon ? addonName(entry.author_name, entry.addon_display_name) : entry.author_name}
        role={t(entry.by_addon ? 'entry.role.addon' : 'entry.role.agent')}>
        <p className="talk-kind">{t('entry.noteForAgents')}</p>
        <p className="body">{entry.body}</p>
      </Written>
    )
  }
  if (entry.kind === 'announcement') {
    // The core lists the recipients of the child's customer only for an announcement of a child's
    // parent, and of the customers within the agent's access otherwise: the summary says which.
    const announcedTo = entry.from_parent ? 'entry.announcedToCustomer'
      : allCustomers ? 'entry.announcedTo' : 'entry.announcedToYours'
    return (
      <Written look="announcement" now={now} at={entry.created_at} who={entry.author_name} role={t('entry.role.agent')}>
        <p className="talk-kind">{t('entry.announcement')}</p>
        <p className="subject">{entry.subject}</p>
        <p className="body">{entry.body}</p>
        {/* A long list starts folded, so that the conversation around it stays readable. */}
        <details className="recipients" open={entry.recipients.length <= 5}>
          <summary>{t(announcedTo, { count: entry.recipients.length })}</summary>
          <ul>
            {entry.recipients.map((r) => (
              <li key={r.requester_id}>
                <span>{r.name ? <>{r.name} <span className="muted">&lt;{r.address}&gt;</span></> : r.address}</span>
                <span className="muted">{r.customer_name}</span>
                <SendStatus sentAt={r.sent_at} gaveUp={r.gave_up} />
              </li>
            ))}
          </ul>
        </details>
      </Written>
    )
  }
  if (entry.kind === 'remote_session') {
    return (
      <Written look="remote-session" now={now} at={entry.started_at} who={entry.agent_name} role={t('entry.role.agent')}>
        <p className="talk-kind">{t('entry.remoteSession')}</p>
        <p className="body">
          {rich('entry.remoteSessionBody', {
            view: t(`remoteAccess.${entry.view}`), asset: entry.asset_name, addon: addonName(entry.addon, entry.addon_display_name),
            link: (inner) => <a href={assetHref(entry.asset_id)}>{inner}</a>,
          })}{' '}
          <span className="muted">{remoteSessionEnd({ t, formatTime }, entry, entry.link_ends_at)}</span>
        </p>
      </Written>
    )
  }
  if (entry.direction === 'outbound') {
    return (
      <Written look="reply" now={now} at={entry.created_at} who={entry.author_name ?? (entry.from_name || entry.from_address)}
        role={entry.author_name ? t('entry.role.agent') : undefined}>
        <p className="talk-kind">
          <span>{t('entry.reply', { address: entry.to_address ?? '—' })}</span>{' '}
          <SendStatus sentAt={entry.sent_at} gaveUp={entry.gave_up} />
        </p>
        {entry.subject && <p className="subject">{entry.subject}</p>}
        <p className="body">{entry.body_text}</p>
        {!entry.sent_at && entry.gave_up && (
          <p className="error" role="alert">
            {t('entry.gaveUp', { error: entry.last_error ?? t('entry.unknownError') })}
          </p>
        )}
        {!entry.sent_at && !entry.gave_up && entry.last_error && (
          <p className="error">{t('entry.retrying', { error: entry.last_error })}</p>
        )}
      </Written>
    )
  }
  return (
    <Written look="received" now={now} at={entry.created_at} who={entry.from_name || entry.from_address}
      address={entry.from_name ? entry.from_address : undefined}
      role={t(writtenByRequester(entry.from_address, requester) ? 'entry.role.requester' : 'entry.role.sender')}>
      {(entry.written_in_portal || entry.automatic) && (
        <p className="talk-kind"><Tag>{t(entry.written_in_portal ? 'entry.writtenInPortal' : 'entry.automatic')}</Tag></p>
      )}
      {entry.subject && <p className="subject">{entry.subject}</p>}
      <p className="body">{entry.body_text}</p>
    </Written>
  )
}

/** Where an outgoing message stands: sent, still in the outbox, or given up on. */
function SendStatus({ sentAt, gaveUp }: { sentAt?: string | null, gaveUp: boolean }) {
  const { t, formatTime } = useI18n()
  if (sentAt) return <span className="status sent">{t('entry.sent', { time: formatTime(sentAt) })}</span>
  return gaveUp
    ? <span className="status failed">{t('entry.notSent')}</span>
    : <span className="status queued">{t('entry.queued')}</span>
}
