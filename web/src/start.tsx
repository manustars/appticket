// How the web project's two entry points start: the agents' UI (main.tsx) and the requesters'
// portal (portal/main.tsx), with the same fonts, theme and messages.

// The theme's faces, bundled into the build so that the core serves them: no page asks another
// domain for anything. Quicksand for titles, Figtree for the rest (see index.css).
import '@fontsource/figtree/400.css'
import '@fontsource/figtree/500.css'
import '@fontsource/figtree/600.css'
import '@fontsource/figtree/700.css'
import '@fontsource/quicksand/600.css'
import '@fontsource/quicksand/700.css'
import { StrictMode, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { I18nProvider } from './i18n/I18nProvider.tsx'
import { applyLocale, initialLocale, load, type Surface } from './i18n/locale.ts'
import './index.css'

/**
 * Renders `app` in the page's root, speaking the language `surface` keeps in this browser, else
 * the browser's. Only that language's catalog is fetched, before the first render.
 */
export function start(surface: Surface, app: ReactNode) {
  void load(initialLocale(surface)).then((initial) => {
    applyLocale(initial, surface)
    createRoot(document.getElementById('root')!).render(
      <StrictMode>
        <I18nProvider initial={initial} surface={surface}>
          {app}
        </I18nProvider>
      </StrictMode>,
    )
  })
}
