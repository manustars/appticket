// The bar at the top of every page of the agents' UI (.bar in index.css): the wordmark, the
// sections with their counts, the theme switch and the agent's own menu. Between the sections and
// the theme switch is the place of the field that finds things, which is not here yet.
import { useEffect, useRef } from 'react'
import { countAssetProblems } from './api/client'
import { Avatar } from './Avatar'
import { useI18n } from './i18n/context'
import { LanguageSwitcher } from './i18n/LanguageSwitcher'
import { accountHref, adminHref, assetsHref, customersHref, inboxHref, servicesHref } from './route'
import { scrollToShow, type Section } from './sections'
import { allowedAdminTabs, roleLabel, useSession } from './session'
import { ThemeSwitcher } from './ThemeSwitcher'
import { useLoad } from './useAction'
import { useMenu } from './useMenu'
import { usePoll } from './usePoll'

interface Props {
  /** The section the page is in, if any. */
  section: Section | null
  /** Whether the page is the agent's account, which their menu leads to. */
  onAccount: boolean
  /** The ticket list as last filtered. */
  listHref: string
  /** How many tickets that list has, and how many messages the inbox; null while not known. */
  tickets: number | null
  inbox: number | null
  onSignOut: () => void
  onSignedOut: () => void
}

export function Bar({ section, onAccount, listHref, tickets, inbox, onSignOut, onSignedOut }: Props) {
  const { t, formatNumber } = useI18n()
  const session = useSession()
  const admin = allowedAdminTabs(session).length > 0
  const current = (s: Section) => (section === s ? 'page' : undefined)
  const sections = useCurrentInView(`${section} ${admin}`)

  return (
    <header className="bar">
      <p className="wordmark">{t('app.title')}</p>
      {/* The section the keyboard comes to is shown whole: a browser leaves one that is half in view
          where it is, its focus ring cut. */}
      <nav className="sections" aria-label={t('desk.sections')} ref={sections}
        onFocus={(e) => bringIntoView(e.currentTarget, e.target)}>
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
        {admin && <a href={adminHref()} aria-current={current('admin')}>{t('desk.admin')}</a>}
      </nav>
      <ThemeSwitcher />
      <AgentMenu onAccount={onAccount} onSignOut={onSignOut} />
    </header>
  )
}

/** The room kept around a section when the sections' box scrolls to show it, in px. */
const roomAround = 8

/** Scrolls the sections' box, sideways only, by the least that shows `section` whole. */
function bringIntoView(sections: HTMLElement, section: HTMLElement) {
  const start = section.getBoundingClientRect().left - sections.getBoundingClientRect().left
    + sections.scrollLeft - sections.clientLeft
  sections.scrollLeft = scrollToShow(
    { scrolled: sections.scrollLeft, shown: sections.clientWidth },
    { start, size: section.offsetWidth },
    roomAround,
  )
}

/**
 * Keeps the current section in view in a window too narrow for all the sections, where their box
 * scrolls sideways: when the page changes (`shown` says what is shown), and whenever the box or a
 * section changes size, as when the window does or a count arrives. A change of size leaves the box
 * where it is while the focus is on a section, which is the one in view then (the bar's onFocus);
 * a change of page does not, since the focus stays on the section last pressed when the browser's
 * back shows another. Gives the ref of the box.
 */
function useCurrentInView(shown: string) {
  const box = useRef<HTMLElement>(null)
  useEffect(() => {
    const sections = box.current
    if (!sections) return
    const show = () => {
      const current = sections.querySelector<HTMLElement>('[aria-current="page"]')
      if (current) bringIntoView(sections, current)
    }
    show()
    const sizes = new ResizeObserver(() => {
      if (!sections.contains(document.activeElement)) show()
    })
    sizes.observe(sections)
    for (const each of sections.children) sizes.observe(each)
    return () => sizes.disconnect()
  }, [shown])
  return box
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
function AgentMenu({ onAccount, onSignOut }: { onAccount: boolean; onSignOut: () => void }) {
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
          <a href={accountHref} aria-current={onAccount ? 'page' : undefined} onClick={close}>{t('desk.account')}</a>
          <button type="button" onClick={() => { close(); onSignOut() }}>{t('desk.signOut')}</button>
        </div>
      )}
    </div>
  )
}
