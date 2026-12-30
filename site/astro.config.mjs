import { satteri } from '@astrojs/markdown-satteri'
import starlight from '@astrojs/starlight'
import { defineConfig } from 'astro/config'
import linksValidator from 'starlight-links-validator'
import { base, groups, name, origin, repository, version } from './settings.mjs'

export default defineConfig({
  site: origin,
  base: base || '/',
  // The pages are shown as they are written: quotes and dashes too.
  markdown: { processor: satteri({ features: { smartPunctuation: false } }) },
  integrations: [
    starlight({
      // On every page, so that a reader knows which version they are reading about.
      title: `${name} ${version ?? '(main, unreleased)'}`,
      description: `The documentation of ${name}, a help desk`,
      social: [{ icon: 'github', label: 'GitHub', href: repository }],
      sidebar: groups.map(({ label, pages }) => ({ label, items: pages.map(({ slug }) => ({ slug })) })),
      // The build fails on a link to a page or a heading that is not there.
      // The guides also give addresses on the reader's own machine, such as http://localhost:8080.
      plugins: [linksValidator({ errorOnLocalLinks: false })],
    }),
  ],
})
