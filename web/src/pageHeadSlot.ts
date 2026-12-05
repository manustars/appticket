import { createContext } from 'react'

/** Where the shell draws the page head (see PageHead.tsx); null until the shell has it on the page. */
export const PageHeadSlot = createContext<HTMLElement | null>(null)
