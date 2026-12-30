// The bar at the top of every page of the agents' UI (.bar in index.css): the wordmark, the
// sections with their counts, the field that finds things and runs commands, the theme switch and
// the agent's own menu.
import { useCallback, useEffect, useRef, useState, type Dispatch, type ReactNode, type SetStateAction } from 'react'
import { countAssetProblems, type InboxCount } from './api/client'
import { Avatar } from './Avatar'
import { guideHref } from './docs'
import { Find, type FindOpen } from './Find'
import type { Action } from './findRules'
import { useI18n } from './i18n/context'
import type { I18n } from './i18n/translate'
import { LanguageSwitcher } from './i18n/LanguageSwitcher'
import { inboxLimitLines, inboxStanding } from './inboxLimitWords'
import { accountHref, inboxHref } from './route'
import { allowedSections, moreToShow, outOfViewAt, scrollToShow, type Section } from './sections'
import { roleLabel, useSession } from './session'
import { StandingIcon } from './StandingTag'
import { ThemeSwitcher } from './ThemeSwitcher'
import { useLoad } from './useAction'
import { useMenu } from './useMenu'
import { usePoll } from './usePoll'

interface Props {
  /** The section the page is in, if any. */
  section: Section | null
  /** Whether the page is the agent's account, which their menu leads to. */
  accountCurrent: boolean
  /** The ticket list as last filtered. */
  listHref: string
  /** How many tickets that list has; null while not known. */
  tickets: number | null
  /** How many messages wait in the inbox, near its time limit and past it; null while not known. */
  inbox: InboxCount | null
  /** Whether the panel that finds things, or the list of the shortcuts, is open. */
  find: FindOpen
  onFind: Dispatch<SetStateAction<FindOpen>>
  /** Runs an action picked in the panel that finds things. */
  onAction: (action: Exclude<Action, 'shortcuts'>) => void
  /** Goes to a section or to what was found there, called `name`. */
  onOpen: (href: string, name: string) => void
  /** The agent asks to sign out. */
  onLeave: () => void
  /** The core no longer knows the session. */
  onSignedOut: () => void
}

export function Bar({ section, accountCurrent, listHref, tickets, inbox, find, onFind, onAction, onOpen, onLeave, onSignedOut }: Props) {
  const { t, formatNumber } = useI18n()
  const stands = inbox && inboxStanding(inbox)
  const sections = allowedSections(useSession(), listHref)
  const current = (s: Section) => (section === s ? 'page' : undefined)
  // The count of the tickets is of the list as filtered, as the list itself shows it.
  const counts: Partial<Record<Section, ReactNode>> = {
    tickets: tickets !== null && <span className="section-count">{formatNumber(tickets)}</span>,
    inbox: inbox && <WaitingCount inbox={inbox} />,
  }
  const { box, more, iconHiddenAt } = useSectionsInView(section, sections.length)

  return (
    <header className="bar">
      <p className="wordmark">{t('app.title')}</p>
      <div className="sections-room">
        {/* The section the keyboard comes to is shown whole: a browser leaves one that is half in view
            where it is, its focus ring cut. Not one the pointer presses, which would go from under
            the pointer before its release; the page it opens brings it into view. */}
        <nav className="sections" aria-label={t('desk.sections')} ref={box} data-more={more}
          onFocus={(e) => { if (e.target.matches(':focus-visible')) bringIntoView(e.currentTarget, e.target) }}>
          {sections.map(({ section: s, label, href }) => (s === 'assets' ? (
            <AssetsSection key={s} label={t(label)} href={href} current={current(s)} onSignedOut={onSignedOut} />
          ) : (
            <a key={s} href={href} aria-current={current(s)}>
              {t(label)}{' '}
              {counts[s]}
            </a>
          )))}
        </nav>
        {/* The keyboard goes to the section itself, as this goes away once that is in view. */}
        {inbox && stands && iconHiddenAt && (
          <a className={`inbox-mark ${stands}`} data-at={iconHiddenAt} href={inboxHref} title={limitWords(inbox, t)}
            aria-label={t('desk.inboxNamed', { standing: limitWords(inbox, t) })}
            onClick={() => box.current?.querySelector<HTMLElement>(`[href="${inboxHref}"]`)?.focus()}>
            <StandingIcon standing={stands} />
          </a>
        )}
      </div>
      <Find open={find} setOpen={onFind} sections={sections} onAction={onAction} onOpen={onOpen} onSignedOut={onSignedOut} />
      <ThemeSwitcher />
      <AgentMenu accountCurrent={accountCurrent} onLeave={onLeave} />
    </header>
  )
}

/**
 * The room kept around a section when the sections' box scrolls to show it, in px: more than the
 * fade at the box's ends (1.25rem in index.css), so that the section shown is clear of it.
 */
const roomAround = 24

/** Where `part`, a section or something in one, is along the content of the sections' box. */
function partOf(sections: HTMLElement, part: Element) {
  const { left, width } = part.getBoundingClientRect()
  return { start: left - sections.getBoundingClientRect().left + sections.scrollLeft - sections.clientLeft, size: width }
}

/** Scrolls the sections' box, sideways only, by the least that shows `section` whole. */
function bringIntoView(sections: HTMLElement, section: Element) {
  sections.scrollLeft = scrollToShow(
    seenOf(sections),
    partOf(sections, section),
    roomAround,
  )
}

/** How far from an end of the sections' box the icon has to be to show, in px: clear of what the mark there covers (.inbox-mark in index.css). */
const clearOfTheMark = 18

/** At which end of the sections' box the icon beside the inbox's count is out of view, if there is one. */
function endHidingTheIcon(sections: HTMLElement) {
  const icon = sections.querySelector('.section-count.standing svg')
  return icon ? outOfViewAt(seenOf(sections), partOf(sections, icon), clearOfTheMark) : ''
}

/** Marks the sections cut by the start of their box, for the stylesheet to leave them out beside the mark. */
function markCutSections(sections: HTMLElement) {
  for (const each of sections.children) {
    each.toggleAttribute('data-cut', partOf(sections, each).start < sections.scrollLeft)
  }
}

/** The part of its content that the sections' box shows. */
const seenOf = (sections: HTMLElement) => ({ scrolled: sections.scrollLeft, shown: sections.clientWidth })

/** At which ends of the sections' box sections are out of view. */
const endsWithMore = (sections: HTMLElement) => moreToShow({
  scrolled: sections.scrollLeft, shown: sections.clientWidth, whole: sections.scrollWidth,
})

/**
 * The sections' box in a window too narrow for all the sections, where it scrolls sideways. Gives
 * the ref of the box and `more`, at which of its ends sections are out of view, for the stylesheet
 * to fade those ends, and `iconHiddenAt`, the end beyond which the inbox's icon is, if it has one
 * and it is out of view, for the bar to show it there.
 *
 * The current section is brought into view when the page changes, also while the focus is on
 * another section: a section pressed keeps the focus, and the browser's back then shows a page of
 * another. When the box or a section changes size, as when the window does or a count arrives, the
 * section the keyboard is on is brought into view if there is one, else the current one. The wheel
 * scrolls the box sideways, since it has no scrollbar to drag.
 */
function useSectionsInView(section: Section | null, howMany: number) {
  const box = useRef<HTMLElement>(null)
  const [more, setMore] = useState<ReturnType<typeof moreToShow>>('')
  const [iconHiddenAt, setIconHiddenAt] = useState<ReturnType<typeof outOfViewAt>>('')
  const measure = useCallback((sections: HTMLElement) => {
    setMore(endsWithMore(sections))
    setIconHiddenAt(endHidingTheIcon(sections))
    markCutSections(sections)
  }, [])

  useEffect(() => {
    const sections = box.current
    if (!sections) return
    const scrolled = () => measure(sections)
    const wheel = (e: WheelEvent) => {
      // A wheel that already goes sideways, as a touchpad's, scrolls the box by itself.
      if (e.ctrlKey || Math.abs(e.deltaX) >= Math.abs(e.deltaY)) return
      const before = sections.scrollLeft
      sections.scrollLeft += e.deltaY
      // At the box's end the wheel scrolls the page, as anywhere else.
      if (sections.scrollLeft !== before) e.preventDefault()
    }
    sections.addEventListener('scroll', scrolled, { passive: true })
    sections.addEventListener('wheel', wheel, { passive: false })
    return () => {
      sections.removeEventListener('scroll', scrolled)
      sections.removeEventListener('wheel', wheel)
    }
  }, [measure])

  // `section`: the page changed, and its section comes into view. `howMany`: Administration came
  // or went, and the observer takes the sections there are now.
  useEffect(() => {
    const sections = box.current
    if (!sections) return
    const current = () => sections.querySelector('[aria-current="page"]')
    const show = (which: Element | null) => {
      if (which) bringIntoView(sections, which)
      measure(sections)
    }
    show(current())
    const sizes = new ResizeObserver(() => show(sections.querySelector(':focus-visible') ?? current()))
    sizes.observe(sections)
    for (const each of sections.children) sizes.observe(each)
    return () => sizes.disconnect()
  }, [section, howMany, measure])

  return { box, more, iconHiddenAt }
}

/** How many messages are past the inbox time limit and how many near it, on one line. */
const limitWords = (inbox: InboxCount, t: I18n['t']) => inboxLimitLines(inbox, t).map(({ words }) => words).join(', ')

/**
 * How many messages wait in the inbox. When one is near the inbox time limit or past it the number
 * takes that colour, with an icon beside it, and says how many in words to a screen reader and under
 * the pointer.
 */
function WaitingCount({ inbox }: { inbox: InboxCount }) {
  const { t, formatNumber } = useI18n()
  const standing = inboxStanding(inbox)
  const count = formatNumber(inbox.waiting)
  if (!standing) return <span className="section-count">{count}</span>
  const words = limitWords(inbox, t)
  return (
    <span className={`section-count standing ${standing}`} title={words}>
      <StandingIcon standing={standing} />{count}<span className="visually-hidden">, {words}</span>
    </span>
  )
}

/**
 * Asset states change over minutes, and the count may wait up to 5 seconds on a slow add-on, so it
 * is read every minute, on its own, rather than with the tickets and the inbox.
 */
const problemsRefreshMs = 60_000

/**
 * The Assets section, with the number of assets with a problem beside it, in the danger colour and
 * in words; none at zero, nor while it is not known. Only problems are counted: a laptop that is
 * merely offline is a warning, and would keep the number from ever reaching zero.
 */
function AssetsSection({ label, href, current, onSignedOut }: {
  label: string
  href: string
  current: 'page' | undefined
  onSignedOut: () => void
}) {
  const { t } = useI18n()
  const problems = useLoad(countAssetProblems, onSignedOut)
  usePoll(problems.reload, problemsRefreshMs)
  return (
    <a href={href} aria-current={current}>
      {label}{' '}
      {Boolean(problems.data) && <span className="section-count problems">{t('desk.problems', { count: problems.data ?? 0 })}</span>}
    </a>
  )
}

/**
 * The agent's own menu, at the end of the bar: its button is their avatar, and it holds who they
 * are, their role, the language, the way to their account, the guide and the way out. It is not a list of
 * commands (it holds words and a field), so it is what its button shows and hides, and the Tab key
 * goes through it.
 */
function AgentMenu({ accountCurrent, onLeave }: { accountCurrent: boolean; onLeave: () => void }) {
  const { t } = useI18n()
  const { agent } = useSession()
  const { open, wrapper, button, id, toggle, close, onBlur } = useMenu()
  return (
    <div className="agent-menu" ref={wrapper} onBlur={onBlur}>
      <button ref={button} type="button" className="agent-button" aria-expanded={open}
        aria-controls={open ? id : undefined} aria-label={t('desk.agentMenu', { name: agent.name })}
        onClick={toggle}>
        <Avatar name={agent.name} />
      </button>
      {open && (
        <div id={id} className="agent-menu-panel">
          <p className="who">
            <span className="name">{agent.name}</span>
            <span className="role">{roleLabel(t, { administrator: agent.administrator, name: agent.role_name })}</span>
          </p>
          <label className="agent-language">{t('language.label')} <LanguageSwitcher /></label>
          <a href={accountHref} aria-current={accountCurrent ? 'page' : undefined} onClick={close}>{t('desk.account')}</a>
          <a href={guideHref} target="_blank" rel="noopener noreferrer" onClick={close}>{t('desk.guide')}</a>
          <button type="button" onClick={() => { close(); onLeave() }}>{t('desk.signOut')}</button>
        </div>
      )}
    </div>
  )
}
