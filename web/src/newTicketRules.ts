// The rules of the panel of a new ticket (NewTicket.tsx): what it starts from, whether the agent
// typed something in it, what goes when another customer is chosen, and the filters under which the
// queue lists the ticket once it is opened.
import type { CustomerEntry, Priority } from './api/client'
import { allStates, defaultFilters, type TicketFilters } from './route'
import { chainTo, type PickableTopic } from './topicTree'

export interface AssetChoice {
  id: string
  name: string
  kind: string
}

export interface NewTicketFields {
  /** Its id; '' while none is chosen. */
  customer: string
  /** The requester's address; '' for none. */
  requester: string
  title: string
  /** A topic's id. */
  topic: string | null
  priority: Priority
  /** What was said. */
  note: string
  assets: readonly AssetChoice[]
}

const noFields: NewTicketFields = {
  customer: '', requester: '', title: '', topic: null, priority: 'normal', note: '', assets: [],
}

/** What of a link cannot be filled in: the sentence that says so. */
export type Refused = 'customer' | 'asset' | 'assetRetired' | 'assetOffboarded'

/** The asset a link gives, as the core has it. */
interface GivenAsset extends AssetChoice {
  customer_id: string
  retired_at?: string | null
  holder?: { address?: string | null } | null
}

/**
 * The fields as the address of the panel fills them in, and what of it could not be. `customers` are
 * those that get tickets, within the agent's customer access; an asset given is of its own customer,
 * whatever other one is given, and its holder is the requester to start from.
 */
export function startOf({ customers, customer, asset }: {
  customers: readonly Pick<CustomerEntry, 'id'>[]
  customer: string
  /** Null when none is given; one outside the agent's access is not found, as one that does not exist. */
  asset: GivenAsset | 'notFound' | null
}): { fields: NewTicketFields; refused: Refused | null } {
  const getsTickets = (id: string) => customers.some((c) => c.id === id)
  if (asset === null || asset === 'notFound') {
    const known = getsTickets(customer)
    return {
      fields: { ...noFields, customer: known ? customer : '' },
      refused: asset === 'notFound' ? 'asset' : customer && !known ? 'customer' : null,
    }
  }
  if (!getsTickets(asset.customer_id)) return { fields: noFields, refused: 'assetOffboarded' }
  const fields = { ...noFields, customer: asset.customer_id }
  if (asset.retired_at) return { fields, refused: 'assetRetired' }
  const { id, name, kind } = asset
  return { fields: { ...fields, requester: asset.holder?.address ?? '', assets: [{ id, name, kind }] }, refused: null }
}

/** Whether the fields say something else than they did as the panel opened, so that closing it would lose it. */
export function somethingTyped(now: NewTicketFields, start: NewTicketFields): boolean {
  const asSent = ({ assets, requester, title, note, ...rest }: NewTicketFields) => JSON.stringify([
    rest.customer, rest.topic, rest.priority, requester.trim(), title.trim(), note.trim(), assets.map((a) => a.id),
  ])
  return asSent(now) !== asSent(start)
}

/**
 * The fields once `customer` is chosen, and the names of what is no longer in them: the assets, which
 * are of the customer before, and the holder the panel started from, who is that customer's requester.
 * An address the agent typed stays: only the core knows whose it is.
 */
export function forCustomer(now: NewTicketFields, start: NewTicketFields, customer: string): {
  fields: NewTicketFields
  takenOff: string[]
} {
  const holderGoes = customer !== start.customer && now.requester !== '' && now.requester === start.requester
  return {
    fields: { ...now, customer, assets: [], requester: holderGoes ? '' : now.requester },
    takenOff: [...now.assets.map((a) => a.name), ...(holderGoes ? [now.requester] : [])],
  }
}

/**
 * The filters with which the queue lists a ticket just opened by hand, which is open and assigned to
 * nobody: `filters` itself when it does already, else without those that leave the ticket out or
 * that may, as only the core knows which words and sites are the ticket's. A topic shows the tickets
 * of those under it too, by the `topics` as they are read; null while they are not.
 */
export function queueShowing(filters: TicketFilters, ticket: {
  customer: string
  topic: string | null
  assets: readonly string[]
}, topics: readonly PickableTopic[] | null): TicketFilters {
  const { states, assignee, customer, topic, asset } = filters
  const showsTopic = topic === ticket.topic
    || (topics !== null && ticket.topic !== null && chainTo(topics, ticket.topic)?.some(({ id }) => id === topic))
  const next: TicketFilters = {
    ...defaultFilters,
    states: states.includes('open') ? states : allStates.filter((state) => state === 'open' || states.includes(state)),
    assignee: assignee === 'none' ? assignee : '',
    customer: customer === ticket.customer ? customer : '',
    topic: showsTopic ? topic : '',
    asset: ticket.assets.includes(asset) ? asset : '',
  }
  const same = (Object.keys(next) as (keyof TicketFilters)[]).every((name) => next[name] === filters[name])
  return same ? filters : next
}
