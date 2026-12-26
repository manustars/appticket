// Administration: one page with a tab for each of its screens (adminTabs.ts), of which only those
// the agent may see are shown.
import { allowedAdminTabs, shownAdminTab } from './adminTabs'
import { useI18n } from './i18n/context'
import { PageHead } from './PageHead'
import { adminHref } from './route'
import { useSession } from './session'
import { Tabs } from './Tabs'

/** `tab`: the word the address names the tab by; null when it names none. */
export function Admin({ tab, onChanged, onSignedOut }: {
  tab: string | null
  /** Called after a change to what the inbox says, so that it is read again. */
  onChanged: () => void
  onSignedOut: () => void
}) {
  const { t } = useI18n()
  const session = useSession()
  const allowed = allowedAdminTabs(session)
  const shown = shownAdminTab(tab, session)
  return (
    <div className="page admin">
      <PageHead title={t('admin.title')} />
      {allowed.length > 0 && (
        <Tabs label={t('admin.title')}
          tabs={allowed.map((tab) => ({ href: adminHref(tab.id), label: t(tab.label), current: tab === shown }))} />
      )}
      {shown
        ? <shown.Screen onChanged={onChanged} onSignedOut={onSignedOut} />
        : <p className="notice">{t(session.allCustomers ? 'admin.notAllowed' : 'admin.needsAllCustomers')}</p>}
    </div>
  )
}
