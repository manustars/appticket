// Checks that the theme's colours are readable: every pair below, in the light and the dark theme,
// must reach WCAG AA contrast, 4.5:1 for text and 3:1 for graphics (field borders, focus rings,
// marks). Runs before every build; `npm run contrast` runs it alone.
//
// The colours are read from the custom properties of the first `:root` rule of src/index.css, where
// each colour is `light-dark(<light>, <dark>)`, `var(--other)` or
// `color-mix(in srgb, <colour> <n>%, <colour>)`. Exits 1 when a pair is below its minimum, when a
// pair names a colour that is not there, or when a colour cannot be read.
//
// Lines that only separate (--line, --note-line, --reply-line, --suggest-line, --danger-line,
// --warn-line, --shell-line) carry nothing to read and are not checked; field borders are, as
// --field-line.
import { readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

const stylesheet = join(dirname(fileURLToPath(import.meta.url)), '..', 'src', 'index.css')

const TEXT = 4.5
const GRAPHIC = 3

// [foreground, backgrounds, minimum]: the foreground on each of the backgrounds.
const pairs = [
  // Text and secondary text on every surface and tint they are written on; on the page, also at the
  // brightest point of the dark theme's glow (--glow). Muted text is also the ticket list's dimmed
  // resolved and closed rows, on the surface, on a hovered row (--bg) and on their priority badge.
  ['text', ['bg', 'glow', 'surface', 'raised', 'line', 'note-bg', 'reply-bg', 'suggest-bg', 'danger-bg', 'warn-bg'], TEXT],
  ['muted', ['bg', 'glow', 'surface', 'raised', 'note-bg', 'reply-bg', 'suggest-bg', 'danger-bg', 'warn-bg', 'prio-bg'], TEXT],
  // Links, the current choice and the reply mode's hint, also inside notes and suggestions; buttons
  // filled with the accent.
  ['accent', ['bg', 'glow', 'surface', 'raised', 'note-bg', 'reply-bg', 'suggest-bg'], TEXT],
  // A pressed filter pill: its word and check mark in the accent on the tint of the current choice.
  ['accent', ['pressed-bg'], TEXT],
  ['on-accent', ['accent'], TEXT],
  // Errors and what asks for attention, on the surfaces and in their own tint.
  ['danger', ['bg', 'glow', 'surface', 'raised', 'danger-bg', 'note-bg', 'reply-bg', 'suggest-bg'], TEXT],
  ['on-danger', ['danger'], TEXT],
  ['warn', ['bg', 'glow', 'surface', 'raised', 'warn-bg'], TEXT],
  // Notes, add-ons' suggestions, and the priority badge and the ticket view's High and Urgent
  // priority field: their text and arrow on their fill and the surface (also Urgent's outline, a
  // graphic, on both).
  ['note-ink', ['note-bg', 'surface'], TEXT],
  ['note-button-text', ['note-button'], TEXT],
  ['suggest', ['suggest-bg', 'surface'], TEXT],
  // A proposal's Accept button, filled with the suggestions' colour.
  ['surface', ['suggest'], TEXT],
  ['prio-ink', ['prio-bg', 'surface'], TEXT],
  // The sidebar, and the number of assets with a problem beside Assets there.
  ['shell-text', ['shell-bg', 'shell-active-bg'], TEXT],
  ['shell-muted', ['shell-bg', 'shell-active-bg'], TEXT],
  ['danger', ['shell-bg', 'shell-active-bg'], TEXT],
  // Graphics: field borders (and the filter pills' outline) and the sidebar's mark and focus ring
  // where they sit, the focus ring on the tints the accent is not written on (elsewhere the text
  // pairs above cover it, as they cover the ticket states' shapes: accent and muted on the surface
  // and on --bg). The ticket view's High priority field keeps the field border around its priority
  // fill.
  ['field-line', ['bg', 'glow', 'surface', 'raised', 'note-bg', 'reply-bg', 'suggest-bg', 'shell-bg', 'prio-bg'], GRAPHIC],
  ['accent', ['danger-bg', 'warn-bg'], GRAPHIC],
  // The add-on switch's knob on its track: off, and on.
  ['field-line', ['line'], GRAPHIC],
  ['surface', ['accent'], GRAPHIC],
  ['shell-active', ['shell-bg', 'shell-active-bg'], GRAPHIC],
  // A measure's bar on the asset's page: its fill, in each state's colour or muted without one, on
  // its track.
  ['accent', ['line'], GRAPHIC],
  ['warn', ['line'], GRAPHIC],
  ['danger', ['line'], GRAPHIC],
  ['muted', ['line'], GRAPHIC],
]

const themes = ['light', 'dark']
const errors = []

/** The custom properties of the first `:root` rule: name (without --) -> value as written. */
function declarations(css) {
  const block = /^:root\s*\{([^}]*)\}/m.exec(css.replace(/\/\*[\s\S]*?\*\//g, ''))
  if (!block) {
    errors.push('src/index.css: no `:root { … }` rule at the start of a line')
    return new Map()
  }
  const found = new Map()
  for (const m of block[1].matchAll(/--([\w-]+)\s*:\s*([^;]+);/g)) found.set(m[1], m[2].trim())
  return found
}

/** A function's arguments, split at the commas that are not inside a nested function. */
function args(text) {
  const parts = []
  let depth = 0
  let start = 0
  for (let i = 0; i < text.length; i++) {
    if (text[i] === '(') depth++
    else if (text[i] === ')') depth--
    else if (text[i] === ',' && depth === 0) {
      parts.push(text.slice(start, i).trim())
      start = i + 1
    }
  }
  parts.push(text.slice(start).trim())
  return parts
}

/** A colour as [r, g, b], each 0 to 1. Throws with the reason when it cannot be read. */
function colour(value, theme, tokens, seen) {
  const hex = /^#([0-9a-f]{3}|[0-9a-f]{6})$/i.exec(value)
  if (hex) {
    const digits = hex[1].length === 3 ? [...hex[1]].map((d) => d + d) : hex[1].match(/../g)
    return digits.map((d) => parseInt(d, 16) / 255)
  }
  const call = /^([\w-]+)\((.*)\)$/s.exec(value)
  if (call) {
    const [, name, inner] = call
    const parts = args(inner)
    if (name === 'var' && parts.length === 1 && parts[0].startsWith('--')) {
      return token(parts[0].slice(2), theme, tokens, seen)
    }
    if (name === 'light-dark' && parts.length === 2) {
      return colour(parts[themes.indexOf(theme)], theme, tokens, seen)
    }
    if (name === 'color-mix' && parts.length === 3 && parts[0] === 'in srgb') {
      const first = /^(.*\S)\s+(\d+(?:\.\d+)?)%$/s.exec(parts[1])
      if (first) {
        const share = Number(first[2]) / 100
        const a = colour(first[1], theme, tokens, seen)
        const b = colour(parts[2], theme, tokens, seen)
        return a.map((channel, i) => channel * share + b[i] * (1 - share))
      }
    }
  }
  throw new Error(`cannot read "${value}" (a hex colour, light-dark(), var() or color-mix(in srgb, <colour> <n>%, <colour>))`)
}

/** A custom property's colour in a theme. */
function token(name, theme, tokens, seen = []) {
  if (seen.includes(name)) throw new Error(`--${name} refers to itself through ${seen.map((s) => `--${s}`).join(' -> ')}`)
  const value = tokens.get(name)
  if (value === undefined) throw new Error(`--${name} is not declared`)
  if (value.startsWith('#')) throw new Error(`--${name} is one colour for both themes; write light-dark(<light>, <dark>)`)
  return colour(value, theme, tokens, [...seen, name])
}

/** WCAG 2 relative luminance. */
function luminance(rgb) {
  const [r, g, b] = rgb.map((c) => (c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4))
  return 0.2126 * r + 0.7152 * g + 0.0722 * b
}

function ratio(a, b) {
  const [light, dark] = [luminance(a), luminance(b)].sort((x, y) => y - x)
  return (light + 0.05) / (dark + 0.05)
}

const tokens = declarations(readFileSync(stylesheet, 'utf8'))
let checked = 0
for (const theme of themes) {
  for (const [foreground, backgrounds, minimum] of pairs) {
    for (const background of backgrounds) {
      let contrast
      try {
        contrast = ratio(token(foreground, theme, tokens), token(background, theme, tokens))
      } catch (e) {
        errors.push(`${theme}: --${foreground} on --${background}: ${e.message}`)
        continue
      }
      checked++
      if (contrast < minimum) {
        const kind = minimum === TEXT ? 'text' : 'graphics'
        errors.push(`${theme}: --${foreground} on --${background} is ${contrast.toFixed(2)}:1, below ${minimum}:1 for ${kind}`)
      }
    }
  }
}

if (errors.length) {
  console.error(`contrast: ${errors.length} problem(s) in src/index.css:`)
  for (const e of errors) console.error(`  ${e}`)
  process.exit(1)
}
console.log(`contrast: ${themes.join(', ')} ok, ${checked} pairs`)
