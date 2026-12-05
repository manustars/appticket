// Which theme the UI shows: the agent's choice of Light or Dark for this browser, else the system's.
// The script in index.html applies the stored choice before the first paint, as the root's
// data-theme; this module reads and changes it afterwards. index.css holds both themes' colours.

export const themes = ['system', 'light', 'dark'] as const
export type Theme = (typeof themes)[number]

/** The same key as index.html's script, which runs before any module. */
const storageKey = 'hd.theme'

/** The theme shown now; read from the page, which holds a choice even when storage refused it. */
export function currentTheme(): Theme {
  const shown = document.documentElement.dataset.theme
  return shown === 'light' || shown === 'dark' ? shown : 'system'
}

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
}
