// How the web project's two entry points start: the agents' UI (main.tsx) and the requesters'
// portal (portal/main.tsx), with the same fonts, theme, messages and toasts.

// The theme's faces, bundled into the build so that the core serves them: no page asks another
// domain for anything. Atkinson Hyperlegible Next for everything read, a variable font: one file for
// each script (Latin, and Latin Extended) holding every weight the UI uses, 400 to 800, among those
// it has (200 to 800); Quicksand, at its one weight, for the wordmark alone (see index.css).
import '@fontsource-variable/atkinson-hyperlegible-next/wght.css'
import '@fontsource/quicksand/700.css'
import { StrictMode, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { I18nProvider } from './i18n/I18nProvider.tsx'
import { applyLocale, initialLocale, load, type Surface } from './i18n/locale.ts'
import './index.css'
import { Toasts } from './Toast.tsx'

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
          <Toasts>{app}</Toasts>
        </I18nProvider>
      </StrictMode>,
    )
  })
}
