import { resolve } from 'node:path'
import react from '@vitejs/plugin-react'
import { defineConfig } from 'vite'
import { fontLicences } from './scripts/font-licences.ts'

// Where the core listens; the dev server forwards /api there.
const core = process.env.HD_CORE_URL || 'http://127.0.0.1:8080'

export default defineConfig({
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
