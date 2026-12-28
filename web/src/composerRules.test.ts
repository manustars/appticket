// When the composer sends and when it does not.
import { describe, expect, it } from 'vitest'
import { canSend, composerMode, draftOf, noteInReply, isSendKey, replyInNote, replyPossible, solutionMode, solutionNotice, thenOf, thenStates, whyNotResolve, writtenAs } from './composerRules'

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
  const ticket = { requester: { id: 'r1', addresses: ['ada@example.com'] }, key_requesters: [], state: 'open', can_send_mail: true } as unknown as Parameters<typeof composerMode>[0]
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

describe('the solution a ticket is resolved with', () => {
  type Ticket = Parameters<typeof composerMode>[0]
  const all = { reply: true, note: true }
  const adas = { requester: { id: 'r1', addresses: ['ada@example.com'] }, key_requesters: [], state: 'open', can_send_mail: true } as unknown as Ticket
  const nobodys: Ticket = { ...adas, requester: null }
  const departed = { ...adas, requester: { id: 'r1', addresses: [] } } as unknown as Ticket
  const ofKeys = { ...nobodys, key_requesters: [{ contact_address: 'ivo@example.com' }] } as unknown as Ticket

  it('is a reply to the requester, and a note where there is nobody to reply to', () => {
    expect([adas, nobodys, departed, ofKeys].map(solutionMode)).toEqual(['reply', 'note', 'note', 'note'])
    expect(replyPossible(departed, all)).toBe(false)
  })

  it('is refused to who may not work tickets, or not write it, saying which', () => {
    expect(whyNotResolve(adas, true, all)).toBeNull()
    expect(whyNotResolve(adas, false, { reply: true, note: false })).toBe('work')
    expect(whyNotResolve(adas, true, { reply: false, note: true })).toBe('reply')
    expect(whyNotResolve(nobodys, true, { reply: false, note: true })).toBeNull()
    expect(whyNotResolve(nobodys, true, { reply: true, note: false })).toBe('parentNote')
    expect(whyNotResolve({ ...adas, state: 'resolved' }, false, all), 'nothing left to resolve').toBeNull()
  })

  it('is offered with a reply, and with a note only where the note is one; closing is not', () => {
    expect(thenStates(adas, 'reply', true)).toEqual(['open', 'waiting', 'resolved'])
    expect(thenStates(adas, 'reply', false)).toEqual(['open', 'waiting'])
    expect(thenStates({ ...adas, state: 'resolved' }, 'reply', false), 'it stays resolved').toContain('resolved')
    expect(thenStates(adas, 'note', true)).toEqual([null])
    expect(thenStates(nobodys, 'note', true)).toEqual([null, 'resolved'])
    expect(thenStates(nobodys, 'note', false)).toEqual([null])
    expect(thenStates({ ...nobodys, state: 'resolved' }, 'note', true)).toEqual([null])
    expect(thenStates(ofKeys, 'reply', true)).toContain('resolved')
  })

  it('stays chosen where it is offered; else a reply leaves the ticket waiting, and a note as it is', () => {
    expect(thenOf('resolved', ['open', 'waiting', 'resolved'])).toBe('resolved')
    expect(thenOf('resolved', ['open', 'waiting'])).toBe('waiting')
    expect(thenOf('resolved', [null])).toBeNull()
    expect(thenOf(null, ['open', 'waiting', 'resolved'])).toBe('waiting')
    expect(thenOf(null, [null, 'resolved'])).toBeNull()
  })

  it('is asked for in the words of who gets it, until the ticket is resolved', () => {
    expect(solutionNotice(adas, 'reply', 'resolved')).toBe('reply')
    expect(solutionNotice(adas, 'note', 'resolved')).toBe('notInNote')
    expect(solutionNotice(nobodys, 'note', 'resolved')).toBe('note')
    expect(solutionNotice(ofKeys, 'reply', 'resolved')).toBe('keyRequesters')
    expect(solutionNotice(adas, 'reply', 'waiting')).toBeNull()
    expect(solutionNotice({ ...adas, state: 'resolved' }, 'reply', 'resolved')).toBeNull()
  })

  describe('where the help desk sends no mail', () => {
    const [toAda, toNobody, toKeys] = [adas, nobodys, ofKeys].map((ticket) => ({ ...ticket, can_send_mail: false }))

    it('goes in a note on every ticket, and takes the permission to write one alone', () => {
      expect([toAda, toNobody, toKeys].map(solutionMode)).toEqual(['note', 'note', 'note'])
      expect(whyNotResolve(toAda, true, { reply: false, note: true })).toBeNull()
      expect(whyNotResolve(toAda, true, { reply: true, note: false })).toBe('parentNote')
      expect(whyNotResolve(toAda, false, { reply: true, note: false })).toBe('work')
      expect(thenStates(toAda, 'note', true)).toEqual([null, 'resolved'])
    })

    it('is said not to reach the requester, where there is one', () => {
      expect(solutionNotice(toAda, 'note', 'resolved')).toBe('noteWithoutMail')
      for (const ticket of [toNobody, toKeys]) expect(solutionNotice(ticket, 'note', 'resolved')).toBe('note')
      expect(solutionNotice(toAda, 'note', null)).toBeNull()
    })

    it('leaves no reply to write, whatever was picked or begun', () => {
      for (const ticket of [toAda, toKeys]) {
        expect(replyPossible(ticket, all)).toBe(false)
        expect(composerMode(ticket, null, all)).toBe('note')
        expect(composerMode(ticket, 'reply', all, 'reply')).toBe('note')
      }
    })

    it('says that the text was a reply, until it is edited in the note', () => {
      expect(replyInNote(toAda, 'note', 'reply')).toBe(true)
      expect(replyInNote(toAda, 'note', writtenAs('reply', 'note', 'Restarted it.'))).toBe(false)
      expect(replyInNote(toAda, 'note', null)).toBe(false)
      expect(replyInNote(adas, 'note', 'reply')).toBe(false)
    })
  })
})

describe('what the text in the composer is', () => {
  const all = { reply: true, note: true }
  const alone = { requester: null, key_requesters: [], state: 'open', can_send_mail: true } as unknown as Parameters<typeof composerMode>[0]
  const withKeys = { ...alone, key_requesters: [{ contact_address: 'otto@example.com' }] } as unknown as typeof alone

  it('is what it was begun as, or a note once anything of it is written in one', () => {
    expect(writtenAs(null, 'reply', 'Restart it.')).toBe('reply')
    expect(writtenAs('reply', 'reply', 'Restart it now.')).toBe('reply')
    expect(writtenAs('note', 'reply', 'Their password is weak!')).toBe('note')
    expect(writtenAs('reply', 'note', 'Restart it. They forgot again.')).toBe('note')
    expect(writtenAs('note', 'reply', ' \n')).toBeNull()
  })
  it('is said when a note is in a reply, and not of a reply that was in a note for a moment', () => {
    expect(noteInReply('reply', 'note')).toBe(true)
    expect(noteInReply('note', 'note')).toBe(false)
    expect(noteInReply('reply', writtenAs(null, 'reply', 'Restart it.'))).toBe(false)
    expect(noteInReply('reply', null)).toBe(false)
  })
  it('stays a note when a reply becomes possible while it is written, with no mode picked', () => {
    const before = composerMode(alone, null, all)
    const written = writtenAs(null, before, 'Their password is weak.')
    const after = composerMode(withKeys, null, all, written)
    expect(after).toBe('note')
    expect(draftOf(after, writtenAs(written, after, 'Their password is weak!'), '').mode).toBe('note')
    expect(composerMode(withKeys, null, all, null), 'nothing written').toBe('reply')
    expect(composerMode(withKeys, 'reply', all, written), 'picked').toBe('reply')
    expect(noteInReply(composerMode(withKeys, 'reply', all, written), written), 'and said').toBe(true)
    expect(noteInReply(composerMode(withKeys, null, { reply: true, note: false }, written), written), 'no notes any more').toBe(true)
  })
  it('is kept as a note while one is in a reply, so that who comes back does not find it there unsaid', () => {
    expect(draftOf('reply', 'note', 'Their password is weak.')).toEqual({ mode: 'note', body: 'Their password is weak.' })
    expect(draftOf('reply', 'reply', 'Restart it.').mode).toBe('reply')
    expect(draftOf('note', 'note', 'Asked the supplier.').mode).toBe('note')
  })
})
