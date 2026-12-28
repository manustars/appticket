// The open ticket's conversation, on one card (.conversation-card in index.css): each thing written
// on it, with who wrote it, what they are and when beside it, and its changes as quiet lines between
// them.
import type { ReactNode } from 'react'
import { addonName } from './addon'
import type { TicketChange, TicketDetail, TimelineEntry } from './api/client'
import { Avatar } from './Avatar'
import { Card } from './Card'
import { changeWords, conversationOf, writtenByRequester, type ShownChange } from './conversationItems'
import { useI18n } from './i18n/context'
import { ShortInstant } from './Instant'
import { breakAfterAt } from './people'
import { remoteSessionEnd } from './remoteSession'
import { assetHref, ticketHref } from './route'
import { useSession } from './session'
import { Tag } from './Tag'

export function Conversation({ ticket, writable, history }: {
  ticket: TicketDetail
  /** The agent can write on the ticket, in the composer under the conversation. */
  writable: boolean
  /** The ticket's history, newest first, as far as it could be read. */
  history: readonly TicketChange[]
}) {
  const { t } = useI18n()
  return (
    <Card className="conversation-card">
      {ticket.timeline.length === 0 && <p className="empty">
        {t(writable ? 'ticket.emptyTimelineWrite' : 'ticket.emptyTimeline')}
      </p>}
      {/* Its marks are taken away by the style, and the role with them in some browsers. */}
      <ol role="list">
        {conversationOf(ticket.timeline, history).map((item, i) => item.kind === 'change'
          // Two changes can have one instant, as those an upgrade found recorded: their place tells them apart.
          ? <Change key={`change-${item.at}-${i}`} change={item.change} ticket={ticket} />
          : <Entry key={`${item.entry.kind}-${item.entry.id}`} entry={item.entry} requester={ticket.requester} />)}
      </ol>
    </Card>
  )
}

/** A change of the ticket, in one quiet line: what it did, who or what made it, and when. */
function Change({ change, ticket }: { change: ShownChange; ticket: TicketDetail }) {
  const { t } = useI18n()
  return (
    <li className="conversation-change">
      {changeWords(change, ticket, t)}{' '}
      <ShortInstant at={change.at} />
    </li>
  )
}

/** What is written on a ticket, beside who wrote it, what they are and when. */
function Written({ look, who, address, what, at, children }: {
  /** How it is drawn (.conversation-entry in index.css): never the only thing that says what it is. */
  look: 'received' | 'reply' | 'note' | 'announcement' | 'remote-session'
  who: string
  /** The address it was written from, where the name does not say it. */
  address?: string
  /** What the writer is: an agent, an add-on, the requester. */
  what?: string
  at: string
  children: ReactNode
}) {
  return (
    <li className={`conversation-entry ${look}`}>
      <Avatar name={who} />
      <div className="conversation-who">
        <strong>{breakAfterAt(who)}</strong>
        {address && <span>{breakAfterAt(address)}</span>}
        {what && <span>{what}</span>}
        <ShortInstant at={at} />
      </div>
      <div className="conversation-what">{children}</div>
    </li>
  )
}

function Entry({ entry, requester }: {
  entry: TimelineEntry
  requester: TicketDetail['requester']
}) {
  const { t, rich, formatTime } = useI18n()
  const { allCustomers } = useSession()
  if (entry.kind === 'note') {
    return (
      <Written look="note" at={entry.created_at}
        who={entry.by_addon ? addonName(entry.author_name, entry.addon_display_name) : entry.author_name}
        what={t(entry.by_addon ? 'entry.writer.addon' : 'entry.writer.agent')}>
        <p className="conversation-kind">{t('entry.noteForAgents')}</p>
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
      <Written look="announcement" at={entry.created_at} who={entry.author_name} what={t('entry.writer.agent')}>
        <p className="conversation-kind">{t('entry.announcement')}</p>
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
      <Written look="remote-session" at={entry.started_at} who={entry.agent_name} what={t('entry.writer.agent')}>
        <p className="conversation-kind">{t('entry.remoteSession')}</p>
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
      <Written look="reply" at={entry.created_at} who={entry.author_name ?? (entry.from_name || entry.from_address)}
        what={entry.author_name ? t('entry.writer.agent') : undefined}>
        <p className="conversation-kind">
          <span>
            {entry.sent_on_ticket
              ? rich('entry.replySentOn', {
                address: entry.to_address ?? '—', number: String(entry.sent_on_ticket.number),
                // By its number only where the agent cannot open it.
                link: (inner) => (entry.sent_on_ticket?.title ? <a href={ticketHref(entry.sent_on_ticket.number)}>{inner}</a> : inner),
              })
              : t('entry.reply', { address: entry.to_address ?? '—' })}
          </span>{' '}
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
    <Written look="received" at={entry.created_at} who={entry.from_name || entry.from_address}
      address={entry.from_name ? entry.from_address : undefined}
      what={t(writtenByRequester(entry.from_address, requester) ? 'entry.writer.requester' : 'entry.writer.sender')}>
      {(entry.written_in_portal || entry.automatic) && (
        <p className="conversation-kind"><Tag>{t(entry.written_in_portal ? 'entry.writtenInPortal' : 'entry.automatic')}</Tag></p>
      )}
      {entry.subject && <p className="subject">{entry.subject}</p>}
      <p className="body">{entry.body_text}</p>
    </Written>
  )
}

/** Where an outgoing message stands: sent, still in the outbox, or given up on. */
function SendStatus({ sentAt, gaveUp }: { sentAt?: string | null, gaveUp: boolean }) {
  const { t, formatTime } = useI18n()
  if (sentAt) return <Tag>{t('entry.sent', { time: formatTime(sentAt) })}</Tag>
  return gaveUp
    ? <Tag tone="danger">{t('entry.notSent')}</Tag>
    : <Tag>{t('entry.queued')}</Tag>
}
