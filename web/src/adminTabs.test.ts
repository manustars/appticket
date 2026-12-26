// The tabs of the administration: the address of each, who sees which, and which one an address opens.
import { describe, expect, it } from 'vitest'
import { adminTabs, allowedAdminTabs, shownAdminTab, type AdminTab } from './adminTabs'
import type { Permission } from './api/client'
import { adminHref, parseRoute } from './route'

/** An agent whose role allows `permissions`, with access to all customers unless said. */
const agent = (permissions: Permission[], allCustomers = true) => ({
  can: (permission: Permission) => permissions.includes(permission),
  allCustomers,
})

const everything: Permission[] = [
  'agents.manage', 'roles.manage', 'catalog.manage', 'topics.manage', 'addons.manage', 'mail.view',
]
const ids = (session: ReturnType<typeof agent>) => allowedAdminTabs(session).map((tab) => tab.id)

describe('the tabs an agent sees', () => {
  it('all of them, in order, with every permission', () => {
    expect(ids(agent(everything))).toEqual(
      ['agents', 'roles', 'kinds', 'topics', 'addons', 'mail', 'remote-sessions', 'sla'])
  })

  it.each([
    ['agents.manage', 'agents'],
    ['roles.manage', 'roles'],
    ['catalog.manage', 'kinds'],
    ['topics.manage', 'topics'],
    ['addons.manage', 'addons'],
    ['mail.view', 'mail'],
    ['slas.manage', 'mail'],
  ] as const)('%s alone opens %s, beside the record of remote sessions and the SLAs', (permission, tab) => {
    expect(ids(agent([permission]))).toEqual([tab, 'remote-sessions', 'sla'])
  })

  it('the record of remote sessions and the SLAs need no permission', () => {
    expect(ids(agent([]))).toEqual(['remote-sessions', 'sla'])
  })

  it('none for an agent with a list of customers, whatever the role allows', () => {
    expect(ids(agent(everything, false))).toEqual([])
  })
})

describe('the tab an address opens', () => {
  const shown = (hash: string, session: ReturnType<typeof agent>): AdminTab | null => {
    const route = parseRoute(hash)
    if (route.view !== 'admin') throw new Error(`${hash} leaves the administration`)
    return shownAdminTab(route.tab, session)?.id ?? null
  }

  it('each tab by its own address', () => {
    for (const { id } of adminTabs) expect(shown(adminHref(id), agent(everything))).toBe(id)
  })

  it.each(['#/admin', '#/admin/contracts', '#/admin/Roles'])('%s names no tab: the first the agent may see', (hash) => {
    expect(shown(hash, agent(everything))).toBe('agents')
    expect(shown(hash, agent(['mail.view']))).toBe('mail')
  })

  it('a tab the agent may not see opens nothing in its place', () => {
    expect(shown('#/admin/agents', agent(['mail.view']))).toBeNull()
  })

  it('nothing for an agent with a list of customers', () => {
    expect(shown('#/admin', agent(everything, false))).toBeNull()
    expect(shown('#/admin/agents', agent(everything, false))).toBeNull()
  })
})
