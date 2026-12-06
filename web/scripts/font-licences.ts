// A Vite plugin that writes the licence text of every bundled font into the build, as
// dist/font-licences/<font>.txt: the SIL Open Font License asks that its text travel with the
// fonts. The fonts are the @fontsource and @fontsource-variable packages the bundle takes modules
// from, and each text is the LICENSE file its package ships, read at build time, so the repository
// holds no copy. The build fails when it bundles no font, or when a font's package no longer ships
// its licence text.
//
// It only adds files: it changes neither the entry points nor how the fonts are bundled.
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import type { Plugin } from 'vite'

/** A module inside a font package: the package's folder, its scope and its name. */
const FONT_MODULE = /^(.*[\\/]node_modules[\\/](@fontsource(?:-variable)?)[\\/]([^\\/?]+))[\\/]/

/** The folder inside dist the texts are written to. */
const LICENCE_DIR = 'font-licences'

const isMissing = (e: unknown) => e instanceof Error && 'code' in e && e.code === 'ENOENT'

export function fontLicences(): Plugin {
  return {
    name: 'hd-font-licences',
    apply: 'build',
    generateBundle() {
      // The folder of each font package, by the name its text is written under.
      const fonts = new Map<string, { folder: string; name: string }>()
      for (const id of this.getModuleIds()) {
        const match = FONT_MODULE.exec(id.replace(/^\0/, ''))
        if (match) {
          const [, folder, scope, font] = match
          const file = scope === '@fontsource-variable' ? `${font}-variable` : font
          fonts.set(file, { folder, name: `${scope}/${font}` })
        }
      }
      if (fonts.size === 0) {
        this.error(
          'The bundle takes no font from an @fontsource package, so no font licence text would ' +
            'travel with the build. If the fonts now come from elsewhere, write their licences ' +
            'into the build in their stead and update scripts/font-licences.ts.',
        )
      }
      for (const [file, { folder, name }] of fonts) {
        const path = join(folder, 'LICENSE')
        let text = ''
        try {
          text = readFileSync(path, 'utf8')
        } catch (e) {
          if (!isMissing(e)) this.error(e instanceof Error ? e : String(e))
        }
        if (text.trim() === '') {
          this.error(
            `${name} has no licence text at ${path}, and the SIL Open Font License asks that it ` +
              'travel with the font. Run npm ci; if the package no longer ships its LICENSE ' +
              'file, find where it keeps the text now and update scripts/font-licences.ts.',
          )
        }
        this.emitFile({ type: 'asset', fileName: `${LICENCE_DIR}/${file}.txt`, source: text })
      }
    },
  }
}
