// The state of each thing the administration's Mail and sign-in tab shows, worked out from what the
// core answers; AdminMail.tsx gives each its mark and its words.
import type { Activity, IdentityProviderState, MailState, OutboxState } from './api/client'

/**
 * How reading, sending or signing in through the identity provider goes: a failure since the last
 * success means it is failing now. null: not configured.
 */
export function activityState(activity: Activity | null): 'working' | 'failing' | 'idle' | 'notConfigured' {
  if (!activity) return 'notConfigured'
  const { last_success_at: success, last_error_at: error } = activity
  if (error && (!success || Date.parse(error) >= Date.parse(success))) return 'failing'
  return success ? 'working' : 'idle'
}

/**
 * Local sign-in is switched off only while there is an identity provider, whose configuration can go
 * afterwards: then no agent can sign in.
 */
export function localSignInState(state: IdentityProviderState): 'on' | 'off' | 'lockedOut' {
  if (state.local_sign_in) return 'on'
  return state.openid_connect ? 'off' : 'lockedOut'
}

/**
 * The portal's e-mail link: on, though no link can go out without an address and a server for the
 * help desk's mail, or though it is not known whether there are, or switched off. The core does not
 * say here whether the public address, which links need too, is set. `mail`: null when it could not
 * be read.
 */
export function emailLinkState(on: boolean, mail: MailState | null): 'on' | 'off' | 'cannotSend' | 'notKnown' {
  if (!on) return 'off'
  if (!mail) return 'notKnown'
  return mail.sending && mail.from_address ? 'on' : 'cannotSend'
}

/**
 * The worst there is among the replies not sent: one given up on, one to be tried again, one that
 * only waits.
 */
export function outboxState({ waiting, failing }: OutboxState): 'gaveUp' | 'retrying' | 'waiting' | 'empty' {
  if (failing.some((reply) => reply.given_up)) return 'gaveUp'
  if (failing.length > 0) return 'retrying'
  return waiting > 0 ? 'waiting' : 'empty'
}
