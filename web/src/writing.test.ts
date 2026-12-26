// When the composer sends and when it does not.
import { describe, expect, it } from 'vitest'
import { composerMode, isSendKey, whyNotSent } from './writing'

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
    expect(whyNotSent(ready)).toBeNull()
  })
  it('does not go twice, also when it was emptied meanwhile', () => {
    expect(whyNotSent({ ...ready, sending: true })).toBe('sending')
    expect(whyNotSent({ ...ready, sending: true, body: '' })).toBe('sending')
  })
  it('does not go empty, nor with spaces and lines alone', () => {
    expect(whyNotSent({ ...ready, body: '' })).toBe('empty')
    expect(whyNotSent({ ...ready, body: ' \n\t' })).toBe('empty')
  })
  it('needs an address for a reply, not for a note', () => {
    expect(whyNotSent({ ...ready, addressed: false })).toBe('address')
    expect(whyNotSent({ ...ready, mode: 'note', addressed: false })).toBeNull()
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
