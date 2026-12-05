// The theme's faces, bundled into the build so that the core serves them: no page asks another
// domain for anything. Quicksand for titles, Figtree for the rest (see index.css).
import '@fontsource/figtree/400.css'
import '@fontsource/figtree/500.css'
import '@fontsource/figtree/600.css'
import '@fontsource/figtree/700.css'
import '@fontsource/quicksand/600.css'
import '@fontsource/quicksand/700.css'
import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import App from './App.tsx'
import { I18nProvider } from './i18n/I18nProvider.tsx'
import { applyLocale, initialLocale, load } from './i18n/locale.ts'
import './index.css'

// Only the chosen language's catalog is fetched, before the first render.
void load(initialLocale()).then((initial) => {
  applyLocale(initial)
  createRoot(document.getElementById('root')!).render(
    <StrictMode>
      <I18nProvider initial={initial}>
        <App />
      </I18nProvider>
    </StrictMode>,
  )
})
