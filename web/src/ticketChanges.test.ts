// The changes of a ticket's state and assignee: who may make them, and what undoing one sends.
import { describe, expect, it } from 'vitest'
import type { Permission } from './api/client'
import { leftBy, mayAssign, stillAsLeft, undoOf, type Change, type Standing } from './ticketChanges'

const giulia = { id: 'giulia', name: 'Giulia' }
const marco = { id: 'marco', name: 'Marco' }

const open: Standing = {
  state: 'open', waiting_reason: null, agreed_date: null, turn_since: '2026-12-20T08:00:00Z', assignee: null,
}
const agreed: Standing = {
  ...open, state: 'waiting', waiting_reason: 'agreed_intervention', agreed_date: '2027-01-08',
}
/** Giulia, with these permissions. */
const agent = (...permissions: Permission[]) =>
  ({ agent: { id: 'giulia' }, can: (permission: Permission) => permissions.includes(permission) })
const works = agent('tickets.work')
const assigns = agent('tickets.work', 'tickets.assign')

describe('who may make whom the assignee', () => {
  it.each([
    ['taking a ticket nobody has', 'giulia', null, true],
    ["taking another agent's", 'giulia', 'marco', true],
    ['giving back their own', null, 'giulia', true],
    ["taking the assignee from another agent's", null, 'marco', false],
    ['giving it to another', 'marco', 'giulia', false],
  ])('an agent who works tickets, %s: %4$s', (_, to, now, may) => {
    expect(mayAssign(to, now, works)).toBe(may)
    expect(mayAssign(to, now, assigns)).toBe(true)
  })
})

describe('undoing a change', () => {
  const resolved: Change = { state: { state: 'resolved' } }

  it('puts back the state there was', () => {
    expect(undoOf(resolved, open, works)).toEqual({ state: { state: 'open', waiting_reason: null, agreed_date: null } })
  })

  it('puts back what the ticket waited for, and the date agreed', () => {
    expect(undoOf(resolved, agreed, works)).toEqual(
      { state: { state: 'waiting', waiting_reason: 'agreed_intervention', agreed_date: '2027-01-08' } })
  })

  it('puts back the assignee there was, or nobody', () => {
    expect(undoOf({ assignee: marco }, { ...open, assignee: giulia }, assigns)).toEqual({ assignee: giulia })
    expect(undoOf({ assignee: giulia }, open, works)).toEqual({ assignee: null })
  })

  it('is not offered for closing, which is final', () => {
    expect(undoOf({ state: { state: 'closed' } }, open, assigns)).toBeNull()
  })

  it('is not offered for a ticket that was resolved, which is so again only with its solution', () => {
    for (const state of [{ state: 'open' }, { state: 'waiting', waiting_reason: 'customer' }] as const) {
      expect(undoOf({ state }, { ...open, state: 'resolved' }, assigns)).toBeNull()
    }
  })

  it('is not offered for a ticket whose agreed date has passed, which waits for it no more', () => {
    const passed: Standing = { ...agreed, agreed_date_reached: 'passed' }
    for (const state of [{ state: 'open' }, { state: 'waiting', waiting_reason: 'customer' }] as const) {
      expect(undoOf({ state }, passed, works)).toBeNull()
      expect(undoOf({ state }, { ...agreed, agreed_date_reached: 'today' }, works)).not.toBeNull()
    }
    expect(undoOf({ assignee: giulia }, passed, works)).toEqual({ assignee: null })
  })

  it('is not offered to who could not put the assignee back: a ticket taken from another agent', () => {
    expect(undoOf({ assignee: giulia }, { ...open, assignee: marco }, works)).toBeNull()
    expect(undoOf({ assignee: giulia }, { ...open, assignee: marco }, assigns)).toEqual({ assignee: marco })
  })

  it('is not offered where the change changed nothing, as another agent had made it already', () => {
    expect(undoOf(resolved, { ...open, state: 'resolved' }, works)).toBeNull()
    expect(undoOf({ assignee: giulia }, { ...open, assignee: giulia }, works)).toBeNull()
    expect(undoOf({ state: { state: 'waiting', waiting_reason: 'agreed_intervention', agreed_date: '2027-01-08' } },
      agreed, works)).toBeNull()
  })

  it('is offered for another reason, or date, of a ticket that waited already', () => {
    expect(undoOf({ state: { state: 'waiting', waiting_reason: 'customer', agreed_date: null } }, agreed, works))
      .toEqual({ state: {
        state: 'waiting', waiting_reason: 'agreed_intervention', agreed_date: '2027-01-08', only_if_waiting: true,
      } })
  })
})

describe('whether the ticket is still as the change left it', () => {
  const resolved: Change = { state: { state: 'resolved' } }
  const after: Standing = { ...open, state: 'resolved', turn_since: '2026-12-27T09:00:00Z' }

  it('is, while nobody changed what was changed, whatever else did', () => {
    const left = leftBy(resolved, after)
    expect(stillAsLeft(left, after)).toBe(true)
    expect(stillAsLeft(left, { ...after, assignee: marco })).toBe(true)
  })

  it('is not in another state', () => {
    expect(stillAsLeft(leftBy(resolved, after), { ...after, state: 'open' })).toBe(false)
  })

  it('is not when its turn started again since, as resolved again or written on by its requester', () => {
    expect(stillAsLeft(leftBy(resolved, after), { ...after, turn_since: '2026-12-27T09:00:03Z' })).toBe(false)
  })

  it('is not when it waits for something else, since when it did', () => {
    const left = leftBy({ state: { state: 'waiting', waiting_reason: 'customer' } }, { ...after, state: 'waiting', waiting_reason: 'customer' })
    const now: Standing = { ...after, state: 'waiting', waiting_reason: 'third_party' }
    expect(stillAsLeft(left, now)).toBe(false)
    expect(stillAsLeft(left, { ...now, waiting_reason: 'customer' })).toBe(true)
  })

  it('goes by the change alone where the ticket could not be read after it, or was changed already', () => {
    for (const read of [null, open]) {
      expect(stillAsLeft(leftBy(resolved, read), after)).toBe(true)
      expect(stillAsLeft(leftBy(resolved, read), open)).toBe(false)
    }
  })

  it('is, for an assignee, while the ticket has them', () => {
    const left = leftBy({ assignee: marco }, { ...after, assignee: marco })
    expect(stillAsLeft(left, { ...open, assignee: marco })).toBe(true)
    expect(stillAsLeft(left, { ...open, assignee: giulia })).toBe(false)
    expect(stillAsLeft(left, open)).toBe(false)
    expect(stillAsLeft(leftBy({ assignee: null }, open), open)).toBe(true)
  })
})
