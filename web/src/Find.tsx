// The field of the bar that finds things and runs commands: its button in the bar, Ctrl K, and the
// panel both open over the page (.find in index.css). The panel has the commands first, then the
// tickets, the assets and the requesters with what is typed, from the reads the core has, each
// narrowed there to the agent's customer access.
import { useCallback, useEffect, useId, useRef, useState, type KeyboardEvent, type ReactNode } from 'react'
import { flushSync } from 'react-dom'
import {
  findRequesters, getTicket, isNotFound, listAssets, listTickets,
  type AssetWithState, type FoundRequester, type TicketState,
} from './api/client'
import { addonName } from './addon'
import { Avatar } from './Avatar'
import { DepartedMarker } from './DepartedMarker'
import { Dialog } from './Dialog'
import { commandsFor, firstSure, isFindKey, isMac, matches, moved, searchFor, type Command } from './findRules'
import { useI18n } from './i18n/context'
import { KindIcon } from './KindIcon'
import { requesterLabel } from './people'
import { assetHref, requesterHref, ticketHref } from './route'
import { allowedSections } from './sections'
import { useSession } from './session'
import { findKey, shortcuts } from './shortcuts'
import { AssetStateMark, TicketStateMark } from './StateMark'
import { currentTheme, shownTheme } from './theme'
import { useLoad } from './useAction'

interface Props {
  /** Runs a command other than the list of the shortcuts, which is shown here. */
  onCommand: (command: Exclude<Command, 'shortcuts'>) => void
  /** Goes to what was found. */
  onOpen: (href: string) => void
  onSignedOut: () => void
}

export function Find({ onCommand, onOpen, onSignedOut }: Props) {
  const { t } = useI18n()
  const button = useRef<HTMLButtonElement>(null)
  const [open, setOpen] = useState<'panel' | 'shortcuts' | null>(null)
  const close = useCallback(() => setOpen(null), [])

  // Wherever the keyboard is, also in the composer, which keeps its text and its caret: the panel
  // opens over the page, in place of the list of the shortcuts; pressed again, it closes.
  useEffect(() => {
    const pressed = (e: globalThis.KeyboardEvent) => {
      if (!isFindKey(e, isMac())) return
      // In the browser it is a search of its own.
      e.preventDefault()
      if (!e.repeat) setOpen((now) => (now === 'panel' ? null : 'panel'))
    }
    document.addEventListener('keydown', pressed)
    return () => document.removeEventListener('keydown', pressed)
  }, [])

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
          <Panel onClose={close} onSignedOut={onSignedOut}
            onCommand={(command) => run(() => (command === 'shortcuts' ? setOpen('shortcuts') : onCommand(command)))}
            onOpen={(href) => run(() => onOpen(href))} />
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

/** The most results shown of each kind; one more is asked for, to say that there are others. */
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

/** The tickets `text` finds: the one with that number first, then those with the words. */
async function findTickets(text: string): Promise<FoundTicket[]> {
  const { number, words } = searchFor(text)
  const [exact, listed] = await Promise.all([
    // Asked by itself, as many a title can have the number in it and be before it in the list.
    number === null ? null : getTicket(number).catch((error: unknown) => {
      if (isNotFound(error)) return null
      throw error
    }),
    words === null ? [] : listTickets({ q: words, limit: String(mostShown + 1) }),
  ])
  const found = listed.filter((ticket) => ticket.number !== exact?.number).map((ticket): FoundTicket => ({
    number: ticket.number, title: ticket.title, customer: ticket.customer_name, state: ticket.state,
    who: ticket.requester_name || ticket.requester_email || openedBy(ticket),
  }))
  if (!exact) return found
  return [{
    number: exact.number, title: exact.title, customer: exact.customer.name, state: exact.state,
    who: exact.requester?.name || exact.requester?.email || openedBy(exact),
  }, ...found]
}

const openedBy = (ticket: { opened_by_addon?: string | null; opened_by_addon_display_name?: string | null }) =>
  (ticket.opened_by_addon ? addonName(ticket.opened_by_addon, ticket.opened_by_addon_display_name) : null)

const ifAny = <T,>(text: string, read: (words: string) => Promise<T[]>): Promise<T[]> => {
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
  title: ReactNode
  /** The second line: what it is. */
  about: ReactNode
  run: () => void
}

function Panel({ onCommand, onOpen, onClose, onSignedOut }: {
  onCommand: (command: Command) => void
  onOpen: (href: string) => void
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

  useEffect(() => {
    const pause = setTimeout(() => setAsked(text), pauseMs)
    return () => clearTimeout(pause)
  }, [text])

  // Each on its own: the tickets and the assets can wait for an add-on, and one that cannot be read
  // hides neither the commands nor the others.
  const tickets = useFound(findTickets, asked, onSignedOut)
  const assets = useFound(findAssets, asked, onSignedOut)
  const requesters = useFound(findPeople, asked, onSignedOut)

  // Results are shown only for the text as it is now: Enter never opens what an older one found.
  const current = asked === text
  const { number, words } = searchFor(text)
  const searches = number !== null || words !== null

  const commandWords = (command: Command): { title: string; about: string; finds: string } => {
    const section = allowedSections(session).find((one) => one.section === command)
    if (section) {
      const [title, about] = [t(section.label), t('find.goTo')]
      return { title, about, finds: `${about} ${title}` }
    }
    const [title, about] = [
      command === 'theme'
        ? t(shownTheme(currentTheme()) === 'dark' ? 'find.toLight' : 'find.toDark')
        : t(commandLabels[command as keyof typeof commandLabels]),
      t(commandAbouts[command as keyof typeof commandAbouts]),
    ]
    return { title, about, finds: title }
  }

  const known = ({ data, error }: { data: unknown; error: unknown }) => current && (data !== null || error !== null)
  const all: { name: string; label: string; known: boolean; options: Option[] }[] = [
    {
      name: 'commands',
      label: t('find.commands'),
      known: true,
      options: commandsFor(session).map((command) => ({ command, ...commandWords(command) }))
        .filter(({ finds }) => matches(text, finds))
        .map(({ command, title, about }) => ({
          id: `${id}-${command}`, mark: '›', title, about, run: () => onCommand(command),
        })),
    },
    {
      name: 'tickets',
      label: t('find.tickets'),
      known: known(tickets),
      options: ((current && tickets.data) || []).map((ticket) => ({
        id: `${id}-ticket-${ticket.number}`,
        mark: '#',
        title: ticket.title,
        about: <>#{[ticket.number, ticket.who, ticket.customer].filter((part) => part !== null).join(', ')} <TicketStateMark state={ticket.state} /></>,
        run: () => onOpen(ticketHref(ticket.number)),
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
        run: () => onOpen(assetHref(asset.id)),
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
          </>
        ),
        run: () => onOpen(requesterHref(requester.id)),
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
    : firstSure(all.map((group) => ({ ids: group.options.map((option) => option.id), known: group.known })))

  const reads = [['find.tickets', tickets], ['find.assets', assets], ['find.requesters', requesters]] as const
  const failed = current && searches ? reads.filter(([, { error }]) => error !== null).map(([name]) => t(name)) : []
  const searching = searches && all.some((group) => !group.known)

  const onKeyDown = (e: KeyboardEvent) => {
    if (e.nativeEvent.isComposing) return
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault()
      const next = moved(ids, chosen, e.key === 'ArrowDown' ? 1 : -1)
      setHeld(next)
      if (next) document.getElementById(next)?.scrollIntoView({ block: 'nearest' })
    } else if (e.key === 'Enter') {
      e.preventDefault()
      // Not while it is held down, as from the press that opened the panel.
      if (!e.repeat) options.find((option) => option.id === chosen)?.run()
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
          onChange={(e) => {
            setTyped(e.target.value)
            setHeld(null)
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
                  onMouseMove={() => { if (option.id !== chosen) setHeld(option.id) }}
                  onMouseDown={(e) => e.preventDefault()} onClick={option.run}>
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

/** The commands' words; a section has the bar's, and the theme's say which one it changes to. */
const commandLabels = {
  newTicket: 'tickets.new', mine: 'find.mine', unassigned: 'find.unassigned', everyones: 'find.everyones',
  shortcuts: 'find.shortcuts',
} as const
const commandAbouts = {
  newTicket: 'find.newTicket.about', mine: 'find.whose.about', unassigned: 'find.whose.about',
  everyones: 'find.whose.about', theme: 'find.theme.about', shortcuts: 'find.shortcuts.about',
} as const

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
