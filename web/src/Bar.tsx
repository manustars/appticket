// The bar at the top of every page of the agents' UI (.bar in index.css): the wordmark, the
// sections with their counts, the theme switch and the agent's own menu. Between the sections and
// the theme switch is the place of the field that finds things, which is not here yet.
import { useEffect, useRef, useState } from 'react'
import { allowedAdminTabs } from './adminTabs'
import { countAssetProblems } from './api/client'
import { Avatar } from './Avatar'
import { useI18n } from './i18n/context'
import { LanguageSwitcher } from './i18n/LanguageSwitcher'
import { accountHref, adminHref, assetsHref, customersHref, inboxHref, servicesHref, statisticsHref } from './route'
import { moreToShow, scrollToShow, type Section } from './sections'
import { roleLabel, useSession } from './session'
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
  /** How many messages wait in the inbox; null while not known. */
  inbox: number | null
  /** The agent asks to sign out. */
  onLeave: () => void
  /** The core no longer knows the session. */
  onSignedOut: () => void
}

export function Bar({ section, accountCurrent, listHref, tickets, inbox, onLeave, onSignedOut }: Props) {
  const { t, formatNumber } = useI18n()
  const session = useSession()
  const admin = allowedAdminTabs(session).length > 0
  const current = (s: Section) => (section === s ? 'page' : undefined)
  const { box, more } = useSectionsInView(section, admin)

  return (
    <header className="bar">
      <p className="wordmark">{t('app.title')}</p>
      {/* The section the keyboard comes to is shown whole: a browser leaves one that is half in view
          where it is, its focus ring cut. Not one the pointer presses, which would go from under
          the pointer before its release; the page it opens brings it into view. */}
      <nav className="sections" aria-label={t('desk.sections')} ref={box} data-more={more}
        onFocus={(e) => { if (e.target.matches(':focus-visible')) bringIntoView(e.currentTarget, e.target) }}>
        {/* The count is of the list as filtered, as the list itself shows it. */}
        <a href={listHref} aria-current={current('tickets')}>
          {t('desk.tickets')} {tickets !== null && <span className="section-count">{formatNumber(tickets)}</span>}
        </a>
        <a href={inboxHref} aria-current={current('inbox')}>
          {t('desk.inbox')} {inbox !== null && <span className="section-count">{formatNumber(inbox)}</span>}
        </a>
        <AssetsSection current={current('assets')} onSignedOut={onSignedOut} />
        <a href={customersHref} aria-current={current('customers')}>{t('desk.customers')}</a>
        <a href={servicesHref} aria-current={current('services')}>{t('desk.services')}</a>
        <a href={statisticsHref()} aria-current={current('statistics')}>{t('desk.statistics')}</a>
        {admin && <a href={adminHref()} aria-current={current('admin')}>{t('desk.admin')}</a>}
      </nav>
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

/** Scrolls the sections' box, sideways only, by the least that shows `section` whole. */
function bringIntoView(sections: HTMLElement, section: Element) {
  const start = section.getBoundingClientRect().left - sections.getBoundingClientRect().left
    + sections.scrollLeft - sections.clientLeft
  sections.scrollLeft = scrollToShow(
    { scrolled: sections.scrollLeft, shown: sections.clientWidth },
    { start, size: section.getBoundingClientRect().width },
    roomAround,
  )
}

/** At which ends of the sections' box sections are out of view. */
const endsWithMore = (sections: HTMLElement) => moreToShow({
  scrolled: sections.scrollLeft, shown: sections.clientWidth, whole: sections.scrollWidth,
})

/**
 * The sections' box in a window too narrow for all the sections, where it scrolls sideways. Gives
 * the ref of the box and `more`, at which of its ends sections are out of view, for the stylesheet
 * to fade those ends.
 *
 * The current section is brought into view when the page changes, also while the focus is on
 * another section: a section pressed keeps the focus, and the browser's back then shows a page of
 * another. When the box or a section changes size, as when the window does or a count arrives, the
 * section the keyboard is on is brought into view if there is one, else the current one. The wheel
 * scrolls the box sideways, since it has no scrollbar to drag.
 */
function useSectionsInView(section: Section | null, admin: boolean) {
  const box = useRef<HTMLElement>(null)
  const [more, setMore] = useState<ReturnType<typeof moreToShow>>('')

  useEffect(() => {
    const sections = box.current
    if (!sections) return
    const measure = () => setMore(endsWithMore(sections))
    const wheel = (e: WheelEvent) => {
      // A wheel that already goes sideways, as a touchpad's, scrolls the box by itself.
      if (e.ctrlKey || Math.abs(e.deltaX) >= Math.abs(e.deltaY)) return
      const before = sections.scrollLeft
      sections.scrollLeft += e.deltaY
      // At the box's end the wheel scrolls the page, as anywhere else.
      if (sections.scrollLeft !== before) e.preventDefault()
    }
    sections.addEventListener('scroll', measure, { passive: true })
    sections.addEventListener('wheel', wheel, { passive: false })
    return () => {
      sections.removeEventListener('scroll', measure)
      sections.removeEventListener('wheel', wheel)
    }
  }, [])

  // `section`: the page changed, and its section comes into view. `admin`: Administration came or
  // went, and the observer takes the sections there are now.
  useEffect(() => {
    const sections = box.current
    if (!sections) return
    const current = () => sections.querySelector('[aria-current="page"]')
    const show = (which: Element | null) => {
      if (which) bringIntoView(sections, which)
      setMore(endsWithMore(sections))
    }
    show(current())
    const sizes = new ResizeObserver(() => show(sections.querySelector(':focus-visible') ?? current()))
    sizes.observe(sections)
    for (const each of sections.children) sizes.observe(each)
    return () => sizes.disconnect()
  }, [section, admin])

  return { box, more }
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
function AssetsSection({ current, onSignedOut }: { current: 'page' | undefined; onSignedOut: () => void }) {
  const { t } = useI18n()
  const problems = useLoad(countAssetProblems, onSignedOut)
  usePoll(problems.reload, problemsRefreshMs)
  return (
    <a href={assetsHref()} aria-current={current}>
      {t('desk.assets')}{' '}
      {Boolean(problems.data) && <span className="section-count problems">{t('desk.problems', { count: problems.data ?? 0 })}</span>}
    </a>
  )
}

/**
 * The agent's own menu, at the end of the bar: its button is their avatar, and it holds who they
 * are, their role, the language, the way to their account and the way out. It is not a list of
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
          <button type="button" onClick={() => { close(); onLeave() }}>{t('desk.signOut')}</button>
        </div>
      )}
    </div>
  )
}
