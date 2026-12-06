// The requesters' portal, at /portal: the web project's second entry point (portal/index.html),
// sharing the agents' API client, theme and messages.
import '../fonts.ts'
import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import { I18nProvider } from '../i18n/I18nProvider.tsx'
import { applyLocale, initialLocale, load, type Surface } from '../i18n/locale.ts'
import '../index.css'
import './portal.css'
import { Portal } from './Portal.tsx'

/** The portal keeps the language chosen in this browser apart from the agents' UI. */
const portal: Surface = { storageKey: 'hd.portal.locale', title: 'portal.title' }

// Only the chosen language's catalog is fetched, before the first render.
void load(initialLocale(portal)).then((initial) => {
  applyLocale(initial, portal)
  createRoot(document.getElementById('root')!).render(
    <StrictMode>
      <I18nProvider initial={initial} surface={portal}>
        <Portal />
      </I18nProvider>
    </StrictMode>,
  )
})
