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

/** The permission behind each administration screen. */
const adminTabPermission = {
  agents: 'agents.manage',
  roles: 'roles.manage',
  kinds: 'catalog.manage',
  addons: 'addons.manage',
  mail: 'mail.view',
} as const satisfies Record<AdminTab, Permission>

/**
 * The administration screens that need access to all customers too, as the core requires it so far:
 * the other screens of what belongs to the whole installation join this list as the core starts
 * requiring it for them (ADR 0012).
 */
const needAllCustomers: readonly AdminTab[] = ['agents', 'roles']

/** The administration screens the agent may see, in the order of their tabs. */
export const allowedAdminTabs = ({ can, allCustomers }: Pick<Session, 'can' | 'allCustomers'>): AdminTab[] =>
  adminTabs.filter((tab) => can(adminTabPermission[tab]) && (allCustomers || !needAllCustomers.includes(tab)))

/** Whether one role's permissions are all among another's: what the agent can hand out. */
export const covers = (held: readonly Permission[], wanted: readonly Permission[]) =>
  wanted.every((p) => held.includes(p))

/** A role's name as the screen shows it: the Administrator role's in the agent's language. */
export const roleLabel = (t: I18n['t'], role: { administrator: boolean; name: string }) =>
  role.administrator ? t('role.administrator') : role.name
