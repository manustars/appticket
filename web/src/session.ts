// The signed-in agent, what their role allows and their customer access, for every screen to show
// only what it can do.
// The core decides: hiding an action here is a courtesy, and a refusal is still shown if it comes.
import { createContext, useContext } from 'react'
import type { Agent, Permission } from './api/client'
import type { I18n } from './i18n/translate'
import { adminTabs, type AdminTab } from './route'

export interface Session {
  agent: Agent
  /** Whether the agent's role allows `permission`; an Administrator's allows them all. */
  can: (permission: Permission) => boolean
  /** Whether the agent has access to all customers, which what belongs to the whole installation needs. */
  allCustomers: boolean
  /** Asks the core again, after a change that may touch the agent's own role. */
  refresh: () => Promise<void>
}

export const SessionContext = createContext<Session | null>(null)

export function useSession(): Session {
  const session = useContext(SessionContext)
  if (!session) throw new Error('useSession needs a SessionContext above it')
  return session
}

/**
 * The permission behind each administration screen; none for the record of remote sessions, which
 * every agent with access to all customers reads.
 */
const adminTabPermission = {
  agents: 'agents.manage',
  roles: 'roles.manage',
  kinds: 'catalog.manage',
  topics: 'topics.manage',
  addons: 'addons.manage',
  mail: 'mail.view',
  'remote-sessions': null,
} as const satisfies Record<AdminTab, Permission | null>

/**
 * The administration screens the agent may see, in the order of their tabs: each needs its
 * permission, if any, and all of them access to all customers, as what belongs to the whole
 * installation does (ADR 0012).
 */
export const allowedAdminTabs = ({ can, allCustomers }: Pick<Session, 'can' | 'allCustomers'>): AdminTab[] =>
  allCustomers ? adminTabs.filter((tab) => {
    const permission = adminTabPermission[tab]
    return permission === null || can(permission)
  }) : []

/**
 * Whether the agent may do what belongs to the whole installation with `permission`, such as adding
 * customers or services: it needs access to all customers besides the permission (ADR 0012).
 */
export const canInstallationWide = (
  { can, allCustomers }: Pick<Session, 'can' | 'allCustomers'>,
  permission: Permission,
) => allCustomers && can(permission)

/** Whether one role's permissions are all among another's: what the agent can hand out. */
export const covers = (held: readonly Permission[], wanted: readonly Permission[]) =>
  wanted.every((p) => held.includes(p))

/** A role's name as the screen shows it: the Administrator role's in the agent's language. */
export const roleLabel = (t: I18n['t'], role: { administrator: boolean; name: string }) =>
  role.administrator ? t('role.administrator') : role.name
