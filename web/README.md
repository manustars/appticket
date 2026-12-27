# web

The agents' UI: a React application, built with Vite, that talks to the core only through its REST
API.

```sh
npm install
npm run dev     # dev server; /api is proxied to the core at $HD_CORE_URL (default http://127.0.0.1:8080)
npm run build   # check messages and contrast, type-check and build into dist/
npm run lint
npm test        # unit tests, with Vitest
```

The theme's colours are custom properties at the top of `src/index.css`, each written once as
`light-dark(<light>, <dark>)`, with the radii and the card's shadow beside them and the sizes of the
text in the comment there. `npm run contrast` (also run by `npm run dev` and `npm run build`) checks
the pairs listed in `scripts/contrast-check.mjs` against WCAG AA in both themes, but for the lines
of a chart that guide the eye and carry nothing to read, and the shades of a week's grid, whose
numbers are in its tooltips and its table, which have each a lower minimum of their own; a new
colour that text or a control sits on belongs in that list, and
`scripts/contrast-check.test.mjs` (run by `npm test`) shows that a pair below its minimum fails it.
The fonts (Atkinson Hyperlegible Next for everything read, Quicksand for the wordmark) come from npm
packages and are bundled into the build, so the core serves them; the build also writes each font's
licence text, read from its package, into `dist/font-licences/` (`scripts/font-licences.ts`), and
fails when it bundles no font or when a font's package no longer ships its text.

Dependency versions are pinned exactly (`.npmrc` sets `save-exact`).
