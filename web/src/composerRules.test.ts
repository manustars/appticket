// When the composer sends and when it does not.
import { describe, expect, it } from 'vitest'
import { canSend, composerMode, isSendKey } from './composerRules'

const ctrlEnter = { key: 'Enter', ctrlKey: true, metaKey: false, altKey: false, shiftKey: false, repeat: false, isComposing: false }

describe('the shortcut that sends', () => {
  it('is Ctrl Enter, or Command Enter', () => {
    expect(isSendKey(ctrlEnter)).toBe(true)
    expect(isSendKey({ ...ctrlEnter, ctrlKey: false, metaKey: true })).toBe(true)
  })
  it.each([
    ['Enter alone, which starts a line', { ctrlKey: false }],
    ['the key held down, which would send again', { repeat: true }],
    ['a word still being composed', { isComposing: true }],
    ['another shortcut with Alt', { altKey: true }],
    ['another shortcut with Shift', { shiftKey: true }],
    ['another key', { key: 's' }],
  ])('is not %s', (_, other) => {
    expect(isSendKey({ ...ctrlEnter, ...other })).toBe(false)
  })
})

describe('a text to send', () => {
  const ready = { sending: false, body: 'Hello', mode: 'reply', addressed: true } as const
  it('goes when nothing is missing', () => {
    expect(canSend(ready)).toBe(true)
  })
  it('does not go twice', () => {
    expect(canSend({ ...ready, sending: true })).toBe(false)
  })
  it('does not go empty, nor with spaces and lines alone', () => {
    expect(canSend({ ...ready, body: '' })).toBe(false)
    expect(canSend({ ...ready, body: ' \n\t' })).toBe(false)
  })
  it('needs an address for a reply, not for a note', () => {
    expect(canSend({ ...ready, addressed: false })).toBe(false)
    expect(canSend({ ...ready, mode: 'note', addressed: false })).toBe(true)
  })
})

describe('what the composer writes', () => {
  const ticket = { requester: { id: 'r1' }, key_requesters: [], state: 'open' } as unknown as Parameters<typeof composerMode>[0]
  const all = { reply: true, note: true }
  it('is a reply until the agent picks a note', () => {
    expect(composerMode(ticket, null, all)).toBe('reply')
    expect(composerMode(ticket, 'note', all)).toBe('note')
  })
  it('is the one the role and the ticket allow, whatever was picked', () => {
    expect(composerMode(ticket, 'note', { reply: true, note: false })).toBe('reply')
    expect(composerMode(ticket, 'reply', { reply: false, note: true })).toBe('note')
    expect(composerMode({ ...ticket, state: 'closed' }, 'reply', all)).toBe('note')
    expect(composerMode({ ...ticket, requester: null }, 'reply', all)).toBe('note')
  })
})
