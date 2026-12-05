import type { ReactNode } from 'react'
import type { I18n } from './i18n/translate'

/**
 * What stands for a requester in lists and titles: their name, else their first address. A departed
 * requester can have neither, once their addresses passed to the requester they became elsewhere.
 */
export const requesterLabel = (t: I18n['t'], name: string | null | undefined, address: string | null | undefined) =>
  name || address || t('requester.unnamed')

/**
 * An address that may break after its @ in a narrow column, rather than anywhere, which could leave
 * its closing bracket alone on a line or cut a word in two.
 */
export function breakAfterAt(address: string): ReactNode {
  const at = address.lastIndexOf('@')
  return at < 0 ? address : <>{address.slice(0, at + 1)}<wbr />{address.slice(at + 1)}</>
}
