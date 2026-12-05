// Which theme the UI shows: the agent's choice of Light or Dark for this browser, else the system's.
// The script in index.html applies the stored choice before the first paint; this module reads and
// changes it afterwards. index.css holds the colours of both themes.

export const themes = ['system', 'light', 'dark'] as const
export type Theme = (typeof themes)[number]

/** The same key as index.html's script, which runs before any module. */
const storageKey = 'hd.theme'

const isTheme = (value: unknown): value is Theme =>
  typeof value === 'string' && (themes as readonly string[]).includes(value)

/** The stored choice; storage can be missing or refuse access (private windows, blocked data). */
export function storedTheme(): Theme {
  try {
    const value = localStorage.getItem(storageKey)
    return isTheme(value) ? value : 'system'
  } catch {
    return 'system'
  }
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
    // Not remembered; the choice still holds until the page is reloaded.
  }
}
