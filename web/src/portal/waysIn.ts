// The ways of signing in to the portal its sign-in page offers (docs/domain-rules.md, "Portal").
import type { portalSignInOptions } from '../api/client'

type Options = Awaited<ReturnType<typeof portalSignInOptions>>

/** A link by e-mail, the identity provider with its label, or both; one of the two at least. */
export type WaysIn = { emailLink: true; provider: string | null } | { emailLink: false; provider: string }

/**
 * The ways there are by what the core says; null while it has not said (`undefined`). When it
 * cannot say (`null`), or names none, a link can be asked for all the same: the answer to that says
 * what is wrong.
 */
export function waysIn(options: Options | null | undefined): WaysIn | null {
  if (options === undefined) return null
  const provider = options?.identity_provider?.label ?? null
  if (options?.email_link === false && provider !== null) return { emailLink: false, provider }
  return { emailLink: true, provider }
}
