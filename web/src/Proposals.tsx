// Proposals of add-ons such as the Assistant: suggestions an agent accepts or discards. They are
// marked as suggestions and carry the add-on's reason, so they never pass for the agent's own work.
import { useId, useRef, type ReactNode } from 'react'
import { addonName, inLanguage } from './addon'
import { acceptProposal, discardProposal, type Permission, type Proposal, type TicketDetail } from './api/client'
import { useI18n } from './i18n/context'
import { Problem } from './Problem'
import { useSession } from './session'
import { Tag } from './Tag'
import { TopicPath } from './TopicPicker'
import { useAction } from './useAction'

/**
 * The permission deciding on a proposal needs, as the core checks it: sorting the inbox for one on
 * an inbox message, replying to accept a draft reply, working tickets otherwise.
 */
function needs(proposal: Proposal, onMessage: boolean, accepting: boolean): Permission {
  if (onMessage) return 'inbox.triage'
  if (proposal.content?.kind === 'reply' && accepting) return 'tickets.reply'
  return 'tickets.work'
}

/** The quiet mark that says: an add-on suggests this, nothing has happened yet. */
function SuggestionTag({ by }: { by: Pick<Proposal, 'addon' | 'addon_display_name'> }) {
  const { t } = useI18n()
  return (
    <Tag tone="suggest">
      {t('proposals.suggestedBy', { addon: addonName(by.addon, by.addon_display_name) })}
    </Tag>
  )
}

/** What a proposal would do, in words. */
export function ProposalWhat({ proposal: p }: { proposal: Proposal }) {
  const { t, rich } = useI18n()
  const c = p.content
  if (!c) return <>{t('proposals.unknown')}</>
  switch (c.kind) {
    case 'triage':
      if (c.action === 'open_ticket') {
        return <>{t('proposals.openTicket', { customer: p.customer_name ?? t('proposals.someCustomer') })}</>
      }
      if (c.action === 'attach') return <>{t('proposals.attach', { number: c.ticket_number })}</>
      return <>{t('proposals.discardMessage')}</>
    case 'priority':
      return <>{t('proposals.priority', { priority: t(`priority.${c.priority}`) })}</>
    case 'assets':
      return <>{t('proposals.assets', { assets: p.assets.map((a) => `${a.name} (${a.kind})`).join(', ') })}</>
    case 'services':
      return <>{t('proposals.services', { services: p.services.map((s) => s.name).join(', ') })}</>
    case 'topic':
      // In the agent's language, marked when it was retired since: such a proposal is refused.
      return <>{rich('proposals.topic', { topic: p.topic ? <TopicPath topic={p.topic} /> : t('proposals.someTopic') })}</>
    case 'reply':
      // The composer offers it (ReplyDrafts).
      return null
  }
}

/**
 * One proposal with its reason and the choices the agent's role allows; one this version does not
 * know can only be discarded.
 */
function ProposalItem({ proposal, message, acceptable = true, busy, onAccept, onDiscard, extra }: {
  proposal: Proposal
  /**
   * The inbox message it is on, in words, which names its buttons; absent on a ticket, where what
   * the proposal would do describes them.
   */
  message?: string
  /** False when accepting it is not offered: it opens a ticket the agent cannot open from the message. */
  acceptable?: boolean
  busy: boolean
  onAccept: () => void
  onDiscard: () => void
  extra?: ReactNode
}) {
  const { t, locale } = useI18n()
  const { can } = useSession()
  const whatId = useId()
  const onMessage = message !== undefined
  const canAccept = acceptable && !!proposal.content && can(needs(proposal, onMessage, true))
  const canDiscard = can(needs(proposal, onMessage, false))
  // Follows the language the agent picks, as the add-on wrote it for that language.
  const rationale = inLanguage(proposal.rationale, locale)
  return (
    <li className="proposal">
      <div className="proposal-text">
        <div className="proposal-what" id={whatId}><ProposalWhat proposal={proposal} /></div>
        {rationale && <p className="rationale">{rationale}</p>}
        {extra}
      </div>
      {(canAccept || canDiscard) && (
        <div className="proposal-actions">
          {canAccept && (
            <button type="button" aria-label={onMessage ? t('proposals.acceptNamed', { message }) : undefined}
              aria-describedby={onMessage ? undefined : whatId}
              disabled={busy} onClick={onAccept}>{t('proposals.accept')}</button>
          )}
          {canDiscard && (
            <button type="button" className="quiet"
              aria-label={onMessage ? t('proposals.discardNamed', { message }) : undefined}
              aria-describedby={onMessage ? undefined : whatId}
              disabled={busy} onClick={onDiscard}>
              {/* On a message, discarding the message itself is a button nearby. */}
              {onMessage ? t('proposals.discard') : t('proposals.discardOnTicket')}
            </button>
          )}
        </div>
      )}
    </li>
  )
}

interface TicketProps {
  ticket: TicketDetail
  /**
   * Called after a change: reloads the ticket and the lists. `part` takes the keyboard when what was
   * pressed went away.
   */
  onChanged: (part?: HTMLElement | null) => Promise<void>
  onSignedOut: () => void
}

/** The open proposals on a ticket, under a heading per add-on, but for the draft replies: see ReplyDrafts. */
export function TicketProposals({ ticket, ...rest }: TicketProps) {
  const proposals = ticket.proposals.filter((p) => p.content?.kind !== 'reply')
  const addons = [...new Set(proposals.map((p) => p.addon))]
  return (
    <>
      {addons.map((addon) => (
        <AddonProposals key={addon} addon={addon} proposals={proposals.filter((p) => p.addon === addon)} {...rest} />
      ))}
    </>
  )
}

function AddonProposals({ addon, proposals, onChanged, onSignedOut }: Omit<TicketProps, 'ticket'> & {
  addon: string
  proposals: Proposal[]
}) {
  const { t } = useI18n()
  const action = useAction(onSignedOut)
  const id = useId()
  const section = useRef<HTMLElement>(null)
  const name = addonName(addon, proposals[0]?.addon_display_name ?? null)

  function decide(decision: () => Promise<unknown>) {
    void action.run(async () => { await decision() }).then(() => onChanged(section.current))
  }

  return (
    <section className="context-part" aria-labelledby={`${id}-title`} ref={section} tabIndex={-1}>
      <h2 id={`${id}-title`}>{t('proposals.title', { addon: name })}</h2>
      <p className="hint">{t('proposals.hint', { addon: name })}</p>
      <ul className="proposal-list">
        {proposals.map((p) => (
          <ProposalItem key={p.id} proposal={p} busy={action.busy}
            onAccept={() => decide(() => acceptProposal(p.id))} onDiscard={() => decide(() => discardProposal(p.id))} />
        ))}
      </ul>
      <Problem error={action.error} />
    </section>
  )
}

interface DraftProps extends TicketProps {
  /** Whether a reply can be written on the ticket: without one there is nowhere to put the draft. */
  usable: boolean
  /** While the composer's text is being sent: a draft put in its place would go away with it. */
  held?: boolean
  /** Whether the composer holds text; using a draft asks before replacing it. */
  draftInUse: boolean
  /** Told when a draft to use is asked for, and when it came or was refused. */
  onTaking?: (taking: boolean) => void
  /** The draft the agent uses, for the composer, with the add-on that wrote it as agents read it. */
  onUse?: (addon: string, body: string) => void
  /** Called once a draft is discarded, as its buttons, and the keyboard's place on them, go away. */
  onDiscarded?: () => void
}

/** The draft replies add-ons offer, each in a band over the composer's text: to use or to discard. */
export function ReplyDrafts({ ticket, ...rest }: DraftProps) {
  return ticket.proposals.map((p) => p.content?.kind === 'reply'
    && <ReplyDraft key={p.id} proposal={p} draft={p.content.body} {...rest} />)
}

function ReplyDraft({ proposal: p, draft, usable, held = false, draftInUse, onTaking, onUse, onDiscarded, onChanged, onSignedOut }: Omit<DraftProps, 'ticket'> & {
  proposal: Proposal
  /** What the add-on wrote. */
  draft: string
}) {
  const { t, rich, locale } = useI18n()
  const { can } = useSession()
  const action = useAction(onSignedOut)
  const name = addonName(p.addon, p.addon_display_name)
  const rationale = inLanguage(p.rationale, locale)
  const busy = action.busy || held

  function use() {
    if (draftInUse && !window.confirm(t('proposals.replaceDraft', { addon: name }))) return
    onTaking?.(true)
    let body: string | null = null
    void action.run(async () => {
      body = (await acceptProposal(p.id)).reply_body ?? null
    }).then(async () => {
      onTaking?.(false)
      if (body !== null) onUse?.(name, body)
      await onChanged()
    })
  }

  function discard() {
    void action.run(() => discardProposal(p.id)).then(async (ok) => {
      if (ok) onDiscarded?.()
      await onChanged()
    })
  }

  return (
    <div className="reply-draft">
      <p>{rich('proposals.draftOffered', { addon: name, strong: (inner) => <strong>{inner}</strong> })}</p>
      <div className="proposal-actions">
        {usable && can(needs(p, false, true)) && (
          <button type="button" aria-label={t('proposals.useDraftNamed', { addon: name })} disabled={busy} onClick={use}>
            {t('proposals.useDraft')}
          </button>
        )}
        {can(needs(p, false, false)) && (
          <button type="button" className="quiet" aria-label={t('proposals.discardDraftNamed', { addon: name })}
            disabled={busy} onClick={discard}>{t('proposals.discardDraft')}</button>
        )}
      </div>
      {rationale && <p className="rationale">{rationale}</p>}
      <details>
        <summary>{t('proposals.readDraft')}</summary>
        <blockquote className="draft">{draft}</blockquote>
      </details>
      <Problem error={action.error} />
    </div>
  )
}

/** What accepting a triage proposal did, for the inbox's notice. */
export type TriageDone =
  | { kind: 'opened'; ticket: number }
  | { kind: 'attached'; ticket: number }
  | { kind: 'discarded' }

/** The open proposal on an inbox message: triage, or one this version does not know. */
export function InboxProposal({ proposal: p, canOpenTicket, named, sender, onDone, onDiscarded, onSignedOut }: {
  proposal: Proposal
  /** False when only an agent with access to all customers can open a ticket from the message; the inbox says so. */
  canOpenTicket: boolean
  /** The message in words, for its buttons' names. */
  named: string
  /** The message's sender, for the confirmation before a discard. */
  sender: string
  onDone: (done: TriageDone) => void
  /** The proposal was discarded; the message stays. */
  onDiscarded: () => void
  onSignedOut: () => void
}) {
  const { t } = useI18n()
  const action = useAction(onSignedOut)
  const c = p.content

  function accept() {
    if (c?.kind !== 'triage') return
    // Discarding a message is confirmed whoever suggests it.
    if (c.action === 'discard' && !window.confirm(t('inbox.confirmDiscard', { sender }))) return
    let number: number | null = null
    void action.run(async () => {
      number = (await acceptProposal(p.id)).ticket_number ?? null
    }).then((ok) => {
      if (!ok) return
      if (c.action === 'discard') onDone({ kind: 'discarded' })
      else if (number !== null) onDone({ kind: c.action === 'open_ticket' ? 'opened' : 'attached', ticket: number })
    })
  }

  function discard() {
    void action.run(() => discardProposal(p.id)).then((ok) => { if (ok) onDiscarded() })
  }

  return (
    <div className="inbox-proposal">
      <SuggestionTag by={p} />
      <ul className="proposal-list">
        <ProposalItem proposal={p} message={named} busy={action.busy} onAccept={accept} onDiscard={discard}
          acceptable={canOpenTicket || c?.kind !== 'triage' || c.action !== 'open_ticket'}
          extra={<Problem error={action.error} />} />
      </ul>
    </div>
  )
}
