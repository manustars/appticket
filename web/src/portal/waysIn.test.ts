// The ways of signing in to the portal, from what the core says of them.
import { describe, expect, it } from 'vitest'
import { waysIn } from './waysIn'

const provider = { label: 'Example ID' }

describe('the ways of signing in to the portal', () => {
  it('are not known while the core has not said', () => {
    expect(waysIn(undefined)).toBeNull()
  })
  it('are the e-mail link alone without an identity provider', () => {
    expect(waysIn({ email_link: true })).toEqual({ emailLink: true, provider: null })
    expect(waysIn({ email_link: true, identity_provider: null })).toEqual({ emailLink: true, provider: null })
  })
  it('are both with an identity provider', () => {
    expect(waysIn({ email_link: true, identity_provider: provider })).toEqual({ emailLink: true, provider: 'Example ID' })
  })
  it('are the identity provider alone once the e-mail link is off', () => {
    expect(waysIn({ email_link: false, identity_provider: provider })).toEqual({ emailLink: false, provider: 'Example ID' })
  })
  it('never leave a requester without one: the e-mail link, whose request says what is wrong', () => {
    expect(waysIn(null)).toEqual({ emailLink: true, provider: null })
    expect(waysIn({ email_link: false })).toEqual({ emailLink: true, provider: null })
  })
})
