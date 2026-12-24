// Checks that the theme's colours are readable, before every build; `npm run contrast` runs it
// alone. Exits 1, saying which pairs, when the stylesheet does not pass. The pairs and the check
// are in contrast-check.mjs.
import { readFileSync } from 'node:fs'
import { check, pairs, stylesheet, themes } from './contrast-check.mjs'

const { errors, checked } = check(readFileSync(stylesheet, 'utf8'), pairs)
if (errors.length) {
  console.error(`contrast: ${errors.length} problem(s) in src/index.css:`)
  for (const e of errors) console.error(`  ${e}`)
  process.exit(1)
}
console.log(`contrast: ${themes.join(', ')} ok, ${checked} pairs`)
