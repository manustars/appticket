// Writes the site's pages, src/content/docs, from the repository's Markdown files, which stay where
// they are (settings.mjs lists them). The folder is made again each time and is not in git.
import { mkdirSync, readFileSync, rmSync, statSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { base, pages, repository, version } from '../settings.mjs'
import { convertPage } from './convert.mjs'

const root = fileURLToPath(new URL('../../', import.meta.url))
const out = fileURLToPath(new URL('../src/content/docs/', import.meta.url))
const site = {
  pages, base, repository,
  ref: version ? `v${version}` : 'main',
  isDirectory: (path) => statSync(join(root, path)).isDirectory(),
}

rmSync(out, { recursive: true, force: true })
for (const page of pages) {
  const to = join(out, `${page.slug || 'index'}.md`)
  mkdirSync(dirname(to), { recursive: true })
  writeFileSync(to, convertPage(readFileSync(join(root, page.file), 'utf8'), page, site))
}
console.log(`${pages.length} pages, of ${version ? `version ${version}` : 'the branch main'}`)
