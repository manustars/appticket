// A link to another part of the UI within what may be printed: on paper, which leads nowhere, its words alone.
import type { ComponentProps } from 'react'
import { useOnPaper } from './paper'

export function PageLink(props: ComponentProps<'a'>) {
  return useOnPaper() ? props.children : <a {...props} />
}
