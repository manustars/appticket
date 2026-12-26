import { describe, expect, it } from 'vitest'
import type { Activity, IdentityProviderState, MailState, OutboxState } from './api/client'
import { activityState, emailLinkState, localSignInState, outboxState } from './mailStates'

const activity = (success: string | null, error: string | null): Activity =>
  ({ server: 'mail.example.com:993', last_success_at: success, last_error_at: error, last_error: error && 'timed out' })

describe('how reading, sending or signing in through the identity provider goes', () => {
  it.each([
    ['not configured', null, 'notConfigured'],
    ['nothing tried since the core started', activity(null, null), 'idle'],
    ['only successes', activity('2026-12-10T09:00:00Z', null), 'working'],
    ['a success after the last failure', activity('2026-12-10T09:05:00Z', '2026-12-10T09:00:00Z'), 'working'],
    ['a failure after the last success', activity('2026-12-10T09:00:00Z', '2026-12-10T09:05:00Z'), 'failing'],
    ['a failure at the instant of the last success', activity('2026-12-10T09:00:00Z', '2026-12-10T09:00:00Z'), 'failing'],
    ['a failure, written in another time zone, before the success', activity('2026-12-10T09:00:00Z', '2026-12-10T09:30:00+01:00'), 'working'],
    ['only failures', activity(null, '2026-12-10T09:00:00Z'), 'failing'],
  ])('%s', (_, given, state) => {
    expect(activityState(given)).toBe(state)
  })
})

describe('whether agents can sign in with a local password', () => {
  const given = (local_sign_in: boolean, provider: boolean): IdentityProviderState => ({
    local_sign_in,
    openid_connect: provider ? { label: 'Example ID', activity: activity(null, null) } : null,
    portal: { email_link: true },
  })

  it.each([
    ['on, beside an identity provider', given(true, true), 'on'],
    ['on, the only way', given(true, false), 'on'],
    ['off, for the identity provider', given(false, true), 'off'],
    ['off, though the provider is no longer configured', given(false, false), 'lockedOut'],
  ])('%s', (_, state, expected) => {
    expect(localSignInState(state)).toBe(expected)
  })
})

describe('whether requesters can sign in with an e-mail link', () => {
  const mail = (sends: boolean, address: string | null): MailState =>
    ({ sending: sends ? activity(null, null) : null, from_address: address, outbox: { waiting: 0, failing: [] } })

  it.each([
    ['on, with mail to send it', true, mail(true, 'helpdesk@example.com'), 'on'],
    ['on, with no server that sends mail', true, mail(false, 'helpdesk@example.com'), 'cannotSend'],
    ['on, with no address mail comes from', true, mail(true, null), 'cannotSend'],
    ['on, while how mail goes is not known', true, null, 'notKnown'],
    ['switched off, whatever the mail', false, mail(false, null), 'off'],
    ['switched off, while how mail goes is not known', false, null, 'off'],
  ])('%s', (_, on, given, expected) => {
    expect(emailLinkState(on, given)).toBe(expected)
  })
})

describe('how the outbox is', () => {
  const failing = (...givenUp: boolean[]): OutboxState['failing'] =>
    givenUp.map((given_up) => ({ subject: 'Printer', attempts: given_up ? 8 : 2, given_up }))

  it.each<[string, OutboxState, string]>([
    ['nothing waits', { waiting: 0, failing: [] }, 'empty'],
    ['replies wait for their first attempt', { waiting: 2, failing: [] }, 'waiting'],
    ['a reply that failed will be tried again', { waiting: 2, failing: failing(false) }, 'retrying'],
    ['one was given up on, wherever it is listed', { waiting: 2, failing: failing(false, true) }, 'gaveUp'],
  ])('%s', (_, outbox, state) => {
    expect(outboxState(outbox)).toBe(state)
  })
})
