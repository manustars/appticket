// A Vite plugin that writes the licence text of every bundled font into the build, as
// dist/font-licences/<font>.txt: the SIL Open Font License asks that its text travel with the
// fonts. The fonts are the @fontsource packages among the dependencies in package.json, and each
// text is the LICENSE file its package ships, read from node_modules at build time, so the
// repository holds no copy. The build fails, naming the package, when one no longer ships it.
//
// It only adds files: it changes neither the entry points nor how the fonts are bundled.
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import type { Plugin } from 'vite'

const FONTS = '@fontsource/'
const OUT_DIR = 'font-licences'

interface Licence {
  font: string
  text: string
}

/** The licence of each @fontsource package that the package in `dir` depends on. */
function readLicences(dir: string): Licence[] {
  const manifest = JSON.parse(readFileSync(join(dir, 'package.json'), 'utf8')) as {
    dependencies?: Record<string, string>
  }
  return Object.keys(manifest.dependencies ?? {})
    .filter((name) => name.startsWith(FONTS))
    .map((name) => {
      const file = join(dir, 'node_modules', name, 'LICENSE')
      let text = ''
      try {
        text = readFileSync(file, 'utf8')
      } catch {
        // Missing: reported below, as an empty file is.
      }
      if (text.trim() === '') {
        throw new Error(
          `${name} has no licence text at ${file}, and the SIL Open Font License asks that it ` +
            'travel with the font. Run npm ci; if the package no longer ships its LICENSE file, ' +
            'find where it keeps the text now and update scripts/font-licences.ts.',
        )
      }
      return { font: name.slice(FONTS.length), text }
    })
}

export function fontLicences(): Plugin {
  let licences: Licence[] = []
  return {
    name: 'hd-font-licences',
    apply: 'build',
    buildStart() {
      try {
        licences = readLicences(join(import.meta.dirname, '..'))
      } catch (e) {
        this.error(e instanceof Error ? e.message : String(e))
      }
    },
    generateBundle() {
      for (const { font, text } of licences) {
        this.emitFile({ type: 'asset', fileName: `${OUT_DIR}/${font}.txt`, source: text })
      }
    },
  }
}
