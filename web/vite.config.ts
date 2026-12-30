import { resolve } from 'node:path'
import react from '@vitejs/plugin-react'
import { defineConfig } from 'vite'
import { fontLicences } from './scripts/font-licences.ts'

// Where the core listens; the dev server forwards /api there.
const core = process.env.HD_CORE_URL || 'http://127.0.0.1:8080'

// The address of the documentation the UI links to, fixed as it is built: a build for another
// organization or domain sets HD_DOCS_URL. What is no address of the web fails the build.
const docs = new URL(process.env.HD_DOCS_URL || 'https://manustars.github.io/appticket/')
if (!/^https?:$/.test(docs.protocol)) throw new Error(`HD_DOCS_URL is no http or https address: ${docs}`)

export default defineConfig({
  define: { 'import.meta.env.HD_DOCS_URL': JSON.stringify(docs.href.replace(/\/*$/, '/')) },
  plugins: [react(), fontLicences()],
  build: {
    // Every font and image stays a file: Vite would write the small ones into the stylesheet as
    // data: addresses, which the core's policy for the pages does not load.
    assetsInlineLimit: 0,
    rolldownOptions: {
      // Two pages: the agents' UI at /, the requesters' portal at /portal/ (dist/portal/index.html).
      input: {
        main: resolve(import.meta.dirname, 'index.html'),
        portal: resolve(import.meta.dirname, 'portal/index.html'),
      },
    },
  },
  server: {
    proxy: {
      // The core's REST API.
      '/api': core,
    },
  },
})
