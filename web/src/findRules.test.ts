// The panel that finds things and runs commands: what it offers whom, what a text asks for and how
// the keys move in it.
import { describe, expect, it } from 'vitest'
import type { Permission } from './api/client'
import { commandsFor, firstSure, isFindKey, matches, moved, searchFor } from './findRules'

const agent = (permissions: Permission[], allCustomers = true) => ({
  can: (permission: Permission) => permissions.includes(permission),
  allCustomers,
})

describe('the commands an agent is offered', () => {
  it('go to each section, then what the bench and the bar do', () => {
    expect(commandsFor(agent(['tickets.open', 'agents.manage']))).toEqual([
      'tickets', 'inbox', 'assets', 'customers', 'services', 'statistics', 'admin',
      'newTicket', 'mine', 'unassigned', 'everyones', 'theme', 'shortcuts',
    ])
  })

  it('not the administration, to an agent who may see none of its tabs', () => {
    expect(commandsFor(agent(['tickets.open', 'agents.manage'], false))).not.toContain('admin')
  })

  it('not a new ticket, to an agent whose role does not open tickets', () => {
    expect(commandsFor(agent(['agents.manage']))).not.toContain('newTicket')
  })
})

describe('what is typed finds a command', () => {
  it.each([
    ['', 'Inbox'],
    ['inb', 'Inbox'],
    ['  my TICK ', 'Show my tickets'],
    ['tickets my', 'Show my tickets'],
    ['proprieta', 'Proprietà'],
    ['everyones', "Show everyone's tickets"],
  ])('%j finds %j', (text, words) => {
    expect(matches(text, words)).toBe(true)
  })

  it.each([
    ['box', 'Inbox'],
    ['my inbox', 'Show my tickets'],
    ['#', 'Inbox'],
    ['-', 'Inbox'],
  ])('%j does not find %j', (text, words) => {
    expect(matches(text, words)).toBe(false)
  })
})

describe('what a text asks the core for', () => {
  it.each([
    ['nothing', '', { number: null, words: null }],
    ['only spaces', '   ', { number: null, words: null }],
    ['a letter alone, which nearly everything has', 'a', { number: null, words: null }],
    ['words', '  printer jam ', { number: null, words: 'printer jam' }],
    ['a number with its sign: that ticket alone', '#123', { number: 123, words: null }],
    ['the sign and a space', '# 123', { number: 123, words: null }],
    ['a number: that ticket, and what has it in its words', '123', { number: 123, words: '123' }],
    ['one digit', '7', { number: 7, words: null }],
    ['a number no ticket can have: only words', '12345678901234567890', { number: null, words: '12345678901234567890' }],
    ['the sign alone', '#', { number: null, words: null }],
    ['the sign before a word', '#vpn', { number: null, words: '#vpn' }],
  ])('%s', (_, text, asked) => {
    expect(searchFor(text)).toEqual(asked)
  })
})

describe('the option the keys are on', () => {
  const ids = ['a', 'b', 'c']

  it('is the first there is, once nothing can come before it', () => {
    expect(firstSure([{ ids: ['command'], known: true }, { ids: [], known: false }])).toBe('command')
    expect(firstSure([{ ids: [], known: true }, { ids, known: true }])).toBe('a')
    // The requesters answered before the tickets, whose results are above them.
    expect(firstSure([{ ids: [], known: false }, { ids, known: true }])).toBeNull()
    expect(firstSure([{ ids: [], known: true }])).toBeNull()
  })

  it('goes down and up, round the ends', () => {
    expect(moved(ids, 'a', 1)).toBe('b')
    expect(moved(ids, 'c', 1)).toBe('a')
    expect(moved(ids, 'a', -1)).toBe('c')
    expect(moved([], null, 1)).toBeNull()
  })

  it('is the first or the last when the keys were on none', () => {
    expect(moved(ids, null, 1)).toBe('a')
    expect(moved(ids, null, -1)).toBe('c')
    expect(moved(ids, 'gone', 1)).toBe('a')
  })
})

describe('the key that opens the panel', () => {
  const ctrlK = { key: 'k', ctrlKey: true, metaKey: false, altKey: false, shiftKey: false, isComposing: false }
  const commandK = { ...ctrlK, ctrlKey: false, metaKey: true }

  it('is Ctrl K, also with Caps Lock', () => {
    expect(isFindKey(ctrlK, false)).toBe(true)
    expect(isFindKey({ ...ctrlK, key: 'K' }, false)).toBe(true)
  })

  it('is Command K on a Mac, where Ctrl K cuts a line in a field', () => {
    expect(isFindKey(commandK, true)).toBe(true)
    expect(isFindKey(ctrlK, true)).toBe(false)
    expect(isFindKey(commandK, false)).toBe(false)
  })

  it.each([
    ['K alone', { ctrlKey: false }],
    ['with Alt', { altKey: true }],
    ['with Shift, which is the browser\'s', { shiftKey: true }],
    ['while a word is being composed', { isComposing: true }],
    ['another key', { key: 'j' }],
  ])('is not %s', (_, other) => {
    expect(isFindKey({ ...ctrlK, ...other }, false)).toBe(false)
  })
})
