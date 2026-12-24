// Tabs: the parts of a page as links along a line, the current one marked (.tabs in index.css).
// Each tab has an address of its own, so that a reload and the browser's back keep it.

export interface Tab {
  href: string
  label: string
  current: boolean
}

/** The tabs, named for screen readers by `label`: what they are the parts of. */
export function Tabs({ label, tabs }: { label: string; tabs: Tab[] }) {
  return (
    <nav className="tabs" aria-label={label}>
      {tabs.map((tab) => (
        <a key={tab.href} href={tab.href} aria-current={tab.current ? 'page' : undefined}>{tab.label}</a>
      ))}
    </nav>
  )
}
