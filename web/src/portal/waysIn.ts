// The ways of signing in to the portal its sign-in page offers (docs/domain-rules.md, "Portal").
import type { portalSignInOptions } from '../api/client'

/** What the core says of the ways in. */
export type SignInOptions = Awaited<ReturnType<typeof portalSignInOptions>>

/** A link by e-mail, the identity provider with its label, or both; one of the two at least. */
export type WaysIn = { emailLink: true; provider: string | null } | { emailLink: false; provider: string }

/**
 * The ways there are by what the core says; null while it has not said (`undefined`). When it
 * cannot say (`null`), or names none, a link can be asked for all the same: the answer to that says
 * what is wrong.
 */
export function waysIn(options: SignInOptions | null | undefined): WaysIn | null {
  if (options === undefined) return null
  const provider = options?.identity_provider?.label ?? null
  if (options?.email_link === false && provider !== null) return { emailLink: false, provider }
  return { emailLink: true, provider }
}

/**
 * How long a page waits for the core to say the ways in, in ms, before it offers a link by e-mail
 * all the same; an answer that comes later still counts.
 */
export const longestWait = 5_000

/** Waits for `answer`, no longer than `longestWait`. */
export function waitFor(answer: Promise<void>): Promise<void> {
  return Promise.race([answer, new Promise<void>((resolve) => setTimeout(resolve, longestWait))])
}
