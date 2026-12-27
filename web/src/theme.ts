// Which theme the UI shows: the agent's choice of Light or Dark for this browser, else the system's.
// public/theme.js applies the stored choice before the first paint, as the root's data-theme; this
// module reads and changes it afterwards. index.css holds both themes' colours.

import { useSyncExternalStore } from 'react'

export const themes = ['system', 'light', 'dark'] as const
export type Theme = (typeof themes)[number]

/** The same key as public/theme.js, which runs before any module. */
const storageKey = 'hd.theme'

/** The theme shown now; read from the page, which holds a choice even when storage refused it. */
export function currentTheme(): Theme {
  const shown = document.documentElement.dataset.theme
  return shown === 'light' || shown === 'dark' ? shown : 'system'
}

/** What draws the choice, told when it changes: the bar's switch also when a command makes it. */
const watchers = new Set<() => void>()

function watch(onChange: () => void) {
  watchers.add(onChange)
  return () => watchers.delete(onChange)
}

/** The theme chosen now, following what changes it. */
export const useTheme = (): Theme => useSyncExternalStore(watch, currentTheme)

/** Which of the two the page is in: the choice, else the system's. */
export const shownTheme = (theme: Theme): 'light' | 'dark' =>
  theme !== 'system' ? theme : window.matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light'

/** Shows the theme at once and remembers it in this browser; System forgets the choice. */
export function chooseTheme(theme: Theme) {
  const root = document.documentElement
  if (theme === 'system') delete root.dataset.theme
  else root.dataset.theme = theme
  try {
    if (theme === 'system') localStorage.removeItem(storageKey)
    else localStorage.setItem(storageKey, theme)
  } catch {
    // Not remembered (private windows, blocked data); the choice still holds until the page is
    // reloaded.
  }
  for (const changed of watchers) changed()
}
