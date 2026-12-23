// The Light or Dark choice made in this browser (src/theme.ts), applied before the first paint so
// that no page ever shows the other theme first. Without one, the stylesheet follows the system.
// The agents' page and the portal's load it in their head, before anything else, as a plain script
// of its own: the core's policy for the pages runs no script written inside them.
try {
  const theme = localStorage.getItem('hd.theme')
  if (theme === 'light' || theme === 'dark') document.documentElement.dataset.theme = theme
} catch {
  // Storage refused: the system's theme.
}
