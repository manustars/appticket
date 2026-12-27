// The tabs of the administration, one entry each: its address, its name, who sees it and its
// screen. A new tab is one entry here; the page (Admin.tsx), the bar and the links follow.
import type { ComponentType } from 'react'
import { AdminAddons } from './AdminAddons'
import { AdminAgents } from './AdminAgents'
import { AdminKinds } from './AdminKinds'
import { AdminMail } from './AdminMail'
import { AdminRemoteSessions } from './AdminRemoteSessions'
import { AdminRoles } from './AdminRoles'
import { AdminSla } from './AdminSla'
import { AdminTopics } from './AdminTopics'
import type { Permission } from './api/client'
import type { Key } from './i18n/catalog'
import type { Session } from './session'
import { SlaEditor } from './SlaEditor'

interface Entry {
  /** Its word in the address, `#/admin/<id>`: links to it are written down, so it does not change. */
  id: string
  label: Key
  /**
   * The permission it needs, or those of which any is enough, where the screen shows each agent
   * their part; null for one that every agent with access to all customers sees.
   */
  permission: Permission | readonly Permission[] | null
  /** `onChanged`: after a change to what the inbox says, so that it is read again. */
  Screen: ComponentType<{ onChanged: () => void; onSignedOut: () => void }>
  /** What shows one of the things the tab lists, at an address under the tab's; it draws its own page head. */
  Item?: ComponentType<{ item: string; onChanged: () => void; onSignedOut: () => void }>
}

/** The tabs, in the order they are shown. */
export const adminTabs = [
  { id: 'agents', label: 'admin.agents', permission: 'agents.manage', Screen: AdminAgents },
  { id: 'roles', label: 'admin.roles', permission: 'roles.manage', Screen: AdminRoles },
  { id: 'kinds', label: 'admin.kinds', permission: 'catalog.manage', Screen: AdminKinds },
  { id: 'topics', label: 'admin.topics', permission: 'topics.manage', Screen: AdminTopics },
  { id: 'addons', label: 'admin.addons', permission: 'addons.manage', Screen: AdminAddons },
  { id: 'mail', label: 'admin.mail', permission: ['mail.view', 'slas.manage'], Screen: AdminMail },
  { id: 'remote-sessions', label: 'admin.remoteSessions', permission: null, Screen: AdminRemoteSessions },
  // Read by all of them; its screen lets who manages SLAs change it.
  { id: 'sla', label: 'admin.sla', permission: null, Screen: AdminSla, Item: SlaEditor },
] as const satisfies readonly Entry[]

type Tab = (typeof adminTabs)[number]
export type AdminTab = Tab['id']

/**
 * The tabs the agent may see: each needs its permission, if any, and all of them access to all
 * customers, as what belongs to the whole installation does (ADR 0012).
 */
export const allowedAdminTabs = ({ can, allCustomers }: Pick<Session, 'can' | 'allCustomers'>): Tab[] =>
  allCustomers ? adminTabs.filter(({ permission }) => permission === null || [permission].flat().some(can)) : []

/**
 * The tab the page shows for the word its address names: the first the agent may see when it names
 * none or one there is not; null when it names one they may not see, or they see none.
 */
export function shownAdminTab(named: string | null, session: Pick<Session, 'can' | 'allCustomers'>): Tab | null {
  const allowed = allowedAdminTabs(session)
  const tab = adminTabs.find(({ id }) => id === named) ?? allowed[0]
  return allowed.find((t) => t === tab) ?? null
}
