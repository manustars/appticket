// The field of the bar that finds things and runs commands: its button in the bar, Ctrl K, and the
// panel both open over the page (.find in index.css). The panel has the commands first, then the
// tickets, the assets and the requesters with what is typed, from the reads the core has, each
// narrowed there to the agent's customer access.
import { useCallback, useEffect, useId, useLayoutEffect, useRef, useState, type Dispatch, type KeyboardEvent, type ReactNode, type SetStateAction } from 'react'
import { flushSync } from 'react-dom'
import {
  findRequesters, getTicket, isNotFound, listAssets, listTickets,
  type AssetWithState, type FoundRequester, type TicketState,
} from './api/client'
import { addonName } from './addon'
import { Avatar } from './Avatar'
import { DepartedMarker } from './DepartedMarker'
import { Dialog } from './Dialog'
import { actionsFor, actionWords, firstSure, isFindKey, isMac, matches, moved, searchFor, type Action } from './findRules'
import { useI18n } from './i18n/context'
import { KindIcon } from './KindIcon'
import { requesterLabel } from './people'
import { assetHref, requesterHref, ticketHref, ticketName } from './route'
import type { allowedSections } from './sections'
import { useSession } from './session'
import { findKey, shortcuts } from './shortcuts'
import { AssetStateMark, TicketStateMark } from './StateMark'
import { Tag } from './Tag'
import { otherTheme } from './theme'
import { useLoad } from './useAction'
import { useShortcuts } from './useShortcuts'

/** What is open over the page: the panel, the list of the shortcuts, or null for neither. */
export type FindOpen = 'panel' | 'shortcuts' | null

interface Props {
  open: FindOpen
  /** Opens and closes them; the bench opens the list of the shortcuts too. */
  setOpen: Dispatch<SetStateAction<FindOpen>>
  /** The sections the agent sees, as the bar has them. */
  sections: ReturnType<typeof allowedSections>
  /** Runs an action other than the list of the shortcuts, which is shown here. */
  onAction: (action: Exclude<Action, 'shortcuts'>) => void
  /** Goes to a section or to what was found, called `name`. */
  onOpen: (href: string, name: string) => void
  onSignedOut: () => void
}

export function Find({ open, setOpen, sections, onAction, onOpen, onSignedOut }: Props) {
  const { t } = useI18n()
  const button = useRef<HTMLButtonElement>(null)
  const close = useCallback(() => setOpen(null), [setOpen])
  useShortcuts({ '?': () => setOpen('shortcuts') })

  // Wherever the keyboard is, also in the composer, which keeps its text and its caret: the panel
  // opens over the page, in place of the list of the shortcuts; pressed again, it closes.
  useEffect(() => {
    const pressed = (e: globalThis.KeyboardEvent) => {
      if (!isFindKey(e, isMac())) return
      // In the browser it is a search of its own.
      e.preventDefault()
      if (e.repeat) return
      // Nor over the panel of a new ticket, which running a command or opening a page would close.
      const overAnother = document.querySelector('dialog[open]') !== null
      setOpen((now) => (now === 'panel' || (now === null && overAnother) ? null : 'panel'))
    }
    document.addEventListener('keydown', pressed)
    return () => document.removeEventListener('keydown', pressed)
  }, [setOpen])

  // The panel closes first and gives the focus back, so that what is run can then move it.
  const run = (what: () => void) => {
    flushSync(close)
    what()
  }

  return (
    <>
      <button ref={button} type="button" className="find-button" aria-label={t('find.label')} aria-haspopup="dialog"
        aria-keyshortcuts={isMac() ? 'Meta+K' : 'Control+K'} onClick={() => setOpen('panel')}>
        <Glass />
        <span className="find-words">{t('find.label')}</span>
        <kbd>{t(findKey())}</kbd>
      </button>
      {open === 'panel' && (
        <Dialog label={t('find.label')} className="find" onClose={close} fallback={button}>
          <Panel sections={sections} onClose={close} onSignedOut={onSignedOut}
            onAction={(action) => run(() => (action === 'shortcuts' ? setOpen('shortcuts') : onAction(action)))}
            onOpen={(href, name) => run(() => onOpen(href, name))} />
        </Dialog>
      )}
      {open === 'shortcuts' && (
        <Dialog label={t('shortcuts.title')} className="shortcuts" onClose={close} fallback={button}>
          <Shortcuts onClose={close} />
        </Dialog>
      )}
    </>
  )
}

/** A magnifying glass. */
function Glass() {
  return (
    <svg className="glass" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round"
      aria-hidden="true">
      <circle cx="7" cy="7" r="4.6" />
      <path d="m10.6 10.6 3.4 3.4" />
    </svg>
  )
}

/** How long the typing pauses before the core is asked, in ms. */
const pauseMs = 250

/**
 * The most results shown of each kind. Of the tickets one more is asked for, to say that there are
 * others; the assets come all, as their list has no pages, and the requesters at most 20.
 */
const mostShown = 6

/** A ticket found, from the ticket list or, by its number, from its own page. */
interface FoundTicket {
  number: number
  title: string
  customer: string
  /** The requester, or the add-on that opened it without one. */
  who: string | null
  state: TicketState
}

/** The ticket with the number `text` says, if any: many a title can have it too, and be before it in the list. */
async function findByNumber(text: string): Promise<FoundTicket[]> {
  const { number } = searchFor(text)
  if (number === null) return []
  try {
    const ticket = await getTicket(number)
    return [{
      number, title: ticket.title, customer: ticket.customer.name, state: ticket.state,
      who: ticket.requester?.name || ticket.requester?.email || openedBy(ticket),
    }]
  } catch (error) {
    if (isNotFound(error)) return []
    throw error
  }
}

/** The tickets with the words of `text`. */
const findTickets = (text: string): Promise<FoundTicket[]> => ifAny(text, async (q) =>
  (await listTickets({ q, limit: String(mostShown + 1) })).map((ticket) => ({
    number: ticket.number, title: ticket.title, customer: ticket.customer_name, state: ticket.state,
    who: ticket.requester_name || ticket.requester_email || openedBy(ticket),
  })))

const openedBy = (ticket: { opened_by_addon?: string | null; opened_by_addon_display_name?: string | null }) =>
  (ticket.opened_by_addon ? addonName(ticket.opened_by_addon, ticket.opened_by_addon_display_name) : null)

/** What `read` finds with the words of `text`, if it has any to look for. */
function ifAny<T>(text: string, read: (words: string) => Promise<T[]>): Promise<T[]> {
  const { words } = searchFor(text)
  return words === null ? Promise.resolve([]) : read(words)
}
const findAssets = (text: string): Promise<AssetWithState[]> => ifAny(text, (q) => listAssets({ q }))
const findPeople = (text: string): Promise<FoundRequester[]> => ifAny(text, findRequesters)

/** What `read` finds for `text`: null while it is not known, as for a text typed since. */
function useFound<T>(read: (text: string) => Promise<T[]>, text: string, onSignedOut: () => void) {
  const load = useCallback(() => read(text), [read, text])
  const { data, error } = useLoad(load, onSignedOut)
  return { data, error }
}

/** A line of the panel that can be run. */
interface Option {
  id: string
  /** Drawn before its words, for the eye only. */
  mark: ReactNode
  title: string
  /** The second line: what it is. */
  about: ReactNode
  run: () => void
}

function Panel({ sections, onAction, onOpen, onClose, onSignedOut }: {
  sections: Props['sections']
  onAction: (action: Action) => void
  onOpen: Props['onOpen']
  onClose: () => void
  onSignedOut: () => void
}) {
  const { t, locale } = useI18n()
  const session = useSession()
  const id = useId()
  const list = useRef<HTMLDivElement>(null)
  const [typed, setTyped] = useState('')
  const text = typed.trim()
  // The text the core was last asked about, once the typing paused.
  const [asked, setAsked] = useState('')
  // The option the agent moved to, by its keys or with the pointer; null before they do.
  const [held, setHeld] = useState<string | null>(null)
  // Enter was pressed for the text as it is, before there was anything to run.
  const [ahead, setAhead] = useState(false)

  useEffect(() => {
    const pause = setTimeout(() => setAsked(text), pauseMs)
    return () => clearTimeout(pause)
  }, [text])

  // Each on its own: the tickets and the assets can wait for an add-on, and one that cannot be read
  // hides neither the commands nor the others.
  const byNumber = useFound(findByNumber, asked, onSignedOut)
  const tickets = useFound(findTickets, asked, onSignedOut)
  const assets = useFound(findAssets, asked, onSignedOut)
  const requesters = useFound(findPeople, asked, onSignedOut)

  // Results are shown only for the text as it is now: Enter never opens what an older one found.
  const current = asked === text
  const search = searchFor(text)
  const searches = search.number !== null || search.words !== null

  const words = actionWords(otherTheme())
  const commands: Option[] = [
    ...sections.map(({ section, label, href }) => ({ id: section, title: t(label), about: t('find.goTo'), run: () => onOpen(href, t(label)) }))
      .filter(({ title, about }) => matches(text, `${about} ${title}`)),
    ...actionsFor(session).map((action) => ({ id: action, title: t(words[action].title), about: t(words[action].about), run: () => onAction(action) }))
      .filter(({ title }) => matches(text, title)),
  ].map((command) => ({ ...command, id: `${id}-${command.id}`, mark: '›' }))

  const known = ({ data, error }: { data: unknown; error: unknown }) => current && (data !== null || error !== null)
  const exact = (current && byNumber.data) || []
  const listed = ((current && tickets.data) || []).filter((ticket) => ticket.number !== exact[0]?.number)
  const all: { name: string; label: string; known: boolean; options: Option[] }[] = [
    { name: 'commands', label: t('find.commands'), known: true, options: commands },
    {
      name: 'tickets',
      label: t('find.tickets'),
      known: known(byNumber) && known(tickets),
      options: [...exact, ...listed].map((ticket) => ({
        id: `${id}-ticket-${ticket.number}`,
        mark: '#',
        title: ticket.title,
        about: <>#{[ticket.number, ticket.who, ticket.customer].filter((part) => part !== null).join(', ')} <TicketStateMark state={ticket.state} /></>,
        run: () => onOpen(ticketHref(ticket.number), ticketName(ticket.number, ticket.title)),
      })),
    },
    {
      name: 'assets',
      label: t('find.assets'),
      known: known(assets),
      options: ((current && assets.data) || []).map((asset) => ({
        id: `${id}-asset-${asset.id}`,
        mark: <KindIcon icon={asset.kind_icon} name={asset.kind} />,
        title: asset.name,
        about: (
          <>
            {[asset.kind, asset.customer_name].join(', ')}
            {asset.holder && <>, {t('find.heldBy', { holder: requesterLabel(t, asset.holder.name, asset.holder.address) })}</>}
            {asset.state && <> <AssetStateMark state={asset.state}>{t(`assetState.${asset.state}`)}</AssetStateMark></>}
          </>
        ),
        run: () => onOpen(assetHref(asset.id), asset.name),
      })),
    },
    {
      name: 'requesters',
      label: t('find.requesters'),
      known: known(requesters),
      options: ((current && requesters.data) || []).map((requester) => ({
        id: `${id}-requester-${requester.id}`,
        mark: <Avatar name={requesterLabel(t, requester.name, requester.address)} />,
        title: requesterLabel(t, requester.name, requester.address),
        about: (
          <>
            {[requester.name ? requester.address : null, requester.customer_name].filter(Boolean).join(', ')}
            {requester.departed && <DepartedMarker />}
            {requester.customer_offboarded && <> <Tag tone="ended">{t('marker.offboarded')}</Tag></>}
          </>
        ),
        run: () => onOpen(requesterHref(requester.id), requesterLabel(t, requester.name, requester.address)),
      })),
    },
  ]
  const groups = all.filter((group) => group.options.length > 0)
    .map((group) => (group.name !== 'commands' && group.options.length > mostShown
      ? { ...group, label: t('find.first', { group: group.label, count: mostShown }), options: group.options.slice(0, mostShown) }
      : group))

  const options = groups.flatMap((group) => group.options)
  const ids = options.map((option) => option.id)
  const chosen = held !== null && ids.includes(held) ? held
    : firstSure([
      { ids: commands.map((option) => option.id), known: true },
      // Above the other tickets, it need not wait for them.
      { ids: exact.map((ticket) => `${id}-ticket-${ticket.number}`), known: known(byNumber) },
      ...all.slice(1).map((group) => ({ ids: group.options.map((option) => option.id), known: group.known })),
    ])

  const reads = [['find.tickets', byNumber], ['find.tickets', tickets], ['find.assets', assets], ['find.requesters', requesters]] as const
  const failed = current && searches ? [...new Set(reads.filter(([, { error }]) => error !== null).map(([name]) => t(name)))] : []
  const searching = searches && all.some((group) => !group.known)

  const run = (which: string | null) => options.find((option) => option.id === which)?.run()
  // What Enter pressed ahead runs, once it is there; nothing when a read failed, as what it would
  // have found might have been the first.
  const latestRun = useRef(run)
  useLayoutEffect(() => {
    latestRun.current = run
  })
  const due = ahead && failed.length === 0 ? chosen : null
  useEffect(() => {
    if (due === null) return
    const soon = setTimeout(() => latestRun.current(due), 0)
    return () => clearTimeout(soon)
  }, [due])

  const onKeyDown = (e: KeyboardEvent) => {
    if (e.nativeEvent.isComposing) return
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault()
      const next = moved(ids, chosen, e.key === 'ArrowDown' ? 1 : -1)
      setHeld(next)
      setAhead(false)
      if (next) document.getElementById(next)?.scrollIntoView({ block: 'nearest' })
    } else if (e.key === 'Enter') {
      e.preventDefault()
      // Not while it is held down, as from the press that opened the panel.
      if (e.repeat) return
      if (chosen !== null) run(chosen)
      else if (searching) {
        setAhead(true)
        // Without waiting for the pause in typing.
        setAsked(text)
      }
    }
  }

  return (
    <>
      <div className="find-field">
        <Glass />
        <input type="text" role="combobox" aria-label={t('find.label')} placeholder={t('find.placeholder')}
          aria-expanded={options.length > 0} aria-controls={`${id}-list`} aria-autocomplete="list"
          aria-activedescendant={chosen ?? undefined} autoComplete="off" spellCheck={false} maxLength={200}
          enterKeyHint="go" value={typed} onKeyDown={onKeyDown}
          // Moved on, as to Close: what comes now is no longer waited for.
          onBlur={() => setAhead(false)}
          onChange={(e) => {
            setTyped(e.target.value)
            setHeld(null)
            setAhead(false)
            list.current?.scrollTo(0, 0)
          }} />
        <button type="button" className="quiet" onClick={onClose}>{t('action.close')}<kbd aria-hidden="true">{t('key.escape')}</kbd></button>
      </div>
      <div className="find-list" ref={list}>
        <div role="listbox" id={`${id}-list`} aria-label={t('find.results')}>
          {groups.map((group) => (
            <div key={group.name} role="group" className={`find-${group.name}`} aria-labelledby={`${id}-${group.name}-label`}>
              <p id={`${id}-${group.name}-label`} role="presentation">{group.label}</p>
              {group.options.map((option) => (
                // The keyboard is in the field, whose arrows and Enter do the same.
                <div key={option.id} id={option.id} role="option" aria-selected={option.id === chosen} className="find-option"
                  onMouseMove={(e) => {
                    // Not a result that comes under a pointer at rest, which a browser tells as a move.
                    if (option.id === chosen || (e.movementX === 0 && e.movementY === 0)) return
                    setHeld(option.id)
                    setAhead(false)
                  }}
                  onClick={option.run}>
                  <span className="find-mark" aria-hidden="true">{option.mark}</span>
                  <span className="find-title">{option.title}</span>
                  <span className="find-about">{option.about}</span>
                </div>
              ))}
            </div>
          ))}
        </div>
        {failed.length > 0 && (
          <p className="error" role="alert">
            {t('find.failed', { what: new Intl.ListFormat(locale).format(failed) })}
          </p>
        )}
        {/* What is under way or came of it, read out as it changes; how many results is only heard. */}
        <p role="status" className={options.length > 0 && !searching ? 'visually-hidden' : 'empty'}>
          {searching ? t('find.searching')
            : options.length > 0 ? t('find.count', { count: options.length })
              : failed.length > 0 ? ''
                : searches ? t('find.nothing', { text }) : t('find.more')}
        </p>
      </div>
      <p className="find-keys" aria-hidden="true">
        <span><kbd>{t('key.up')}</kbd> <kbd>{t('key.down')}</kbd> {t('shortcuts.move')}</span>
        <span><kbd>{t('key.enter')}</kbd> {t('shortcuts.run')}</span>
      </p>
    </>
  )
}

/** The list of the shortcuts (shortcuts.ts), by where they hold. */
function Shortcuts({ onClose }: { onClose: () => void }) {
  const { t } = useI18n()
  return (
    <>
      <h2>{t('shortcuts.title')}</h2>
      {shortcuts().map(({ where, list }) => (
        <section key={where}>
          <h3>{t(where)}</h3>
          <dl>
            {list.map(({ keys, does }) => (
              <div key={does}>
                <dt>{keys.map((key) => <kbd key={key}>{t(key)}</kbd>)}</dt>
                <dd>{t(does)}</dd>
              </div>
            ))}
          </dl>
        </section>
      ))}
      <button type="button" onClick={onClose}>{t('action.close')}</button>
    </>
  )
}
