// The requesters' portal, at /portal: the web project's second entry point (portal/index.html),
// sharing the agents' API client, theme and messages.
import type { Surface } from '../i18n/locale.ts'
import { start } from '../start.tsx'
import './portal.css'
import { Portal } from './Portal.tsx'

/** The portal keeps the language chosen in this browser apart from the agents' UI. */
const portal: Surface = { storageKey: 'hd.portal.locale', title: 'portal.title' }

start(portal, <Portal />)
