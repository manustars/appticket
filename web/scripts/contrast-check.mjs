// The check that the theme's colours are readable: every pair below, in the light and the dark
// theme, must reach WCAG AA contrast, 4.5:1 for text and 3:1 for graphics (field borders, focus
// rings, marks). The lines of a chart, which guide the eye and carry nothing to read, have only to
// be seen, and the shades of a week's grid to be told from the one before. contrast.mjs runs it before every build; contrast-check.test.mjs holds it to that:
// a pair below its minimum fails it.
//
// The colours are taken from the custom properties of the first `:root` rule of src/index.css,
// where each colour is `light-dark(<light>, <dark>)`, `var(--other)` or
// `color-mix(in srgb, <colour> <n>%, <colour>)`. It is a problem when a pair is below its minimum,
// when a pair names a colour that is not there, or when a colour's value cannot be parsed.
//
// Lines that only separate (--line, --accent-line, --note-line, --suggest-line, --danger-line,
// --warn-line) carry nothing to read and are not checked; the borders of fields and buttons are, as
// --field-line.
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

export const stylesheet = join(dirname(fileURLToPath(import.meta.url)), '..', 'src', 'index.css')

export const TEXT = 4.5
export const GRAPHIC = 3
/** A line that guides the eye: quiet, but not the same as what it is drawn on. */
export const GUIDE = 1.1
/** A shade of a scale in one hue: told apart from the one before it, with its number elsewhere. */
export const SHADE = 1.3
const kinds = new Map([[TEXT, 'text'], [GRAPHIC, 'graphics'], [GUIDE, 'guiding lines'], [SHADE, 'shades of a scale']])

// The page's ground, at rest and at the strongest point of each of its two glows, and what stands
// on it: the surface, what is raised above it and what is sunk into it.
const surfaces = ['bg', 'glow-accent', 'glow-violet', 'surface', 'raised', 'sunk']
// The soft tints: of the accent (a reply, the current choice), of what asks for attention soon (a
// warning, a High or Urgent priority), of notes, of what is wrong and of add-ons' suggestions.
const tints = ['accent-soft', 'warn-bg', 'note-bg', 'danger-bg', 'suggest-bg']

// [foreground, backgrounds, minimum]: the foreground on each of the backgrounds.
export const pairs = [
  // Text and secondary text on every surface and soft tint; the text also on a menu's entry and on
  // a quiet button under the pointer (--line). Muted text is also a requester's dimmed resolved
  // and closed tickets, on the surface and on a hovered row (--bg), and what a field asks for while it is empty, on the field's fill (--surface).
  ['text', [...surfaces, ...tints, 'line'], TEXT],
  ['muted', [...surfaces, ...tints], TEXT],
  // The accent as text, on every surface and soft tint: links, the current choice (a pressed
  // filter pill on --accent-soft), the reply mode's hint, a reply's tag. The focus ring is in the
  // accent too, and sits on all of these: as text it needs more than a ring does.
  ['accent', [...surfaces, ...tints], TEXT],
  // The accent as a button: the words on its fill, at rest and under the pointer.
  ['on-accent', ['accent', 'accent-hover'], TEXT],
  // Errors and what is wrong, on every surface and soft tint.
  ['danger', [...surfaces, ...tints], TEXT],
  // What asks for attention soon, on every surface and in its own tint: a warning's words, a
  // High priority's tag and the open ticket's High and Urgent priority control (also Urgent's outline,
  // a graphic, on both).
  ['warn', [...surfaces, 'warn-bg'], TEXT],
  // Notes and add-ons' suggestions: their words on their tint and on the surface.
  ['note-ink', ['note-bg', 'surface'], TEXT],
  // A note's button, at rest and under the pointer.
  ['surface', ['note-ink', 'note-hover'], TEXT],
  ['suggest', ['suggest-bg', 'surface'], TEXT],
  // A proposal's Accept button, filled with the suggestions' colour, at rest and under the pointer.
  ['surface', ['suggest', 'suggest-hover'], TEXT],
  // What is as it should be, on every surface.
  ['good', surfaces, TEXT],
  // On the accent's tint: an asset's warning on the chosen line of the panel that finds things, and
  // the count of the inbox with a message near its time limit while the Inbox is the current section.
  ['warn', ['accent-soft'], TEXT],
  // The shape of an add-on's warning on the band of an asset with a problem.
  ['warn', ['danger-bg'], GRAPHIC],
  // An avatar's initials on its fill, in each of its five tints.
  ['avatar-0-ink', ['avatar-0-bg'], TEXT],
  ['avatar-1-ink', ['avatar-1-bg'], TEXT],
  ['avatar-2-ink', ['avatar-2-bg'], TEXT],
  ['avatar-3-ink', ['avatar-3-bg'], TEXT],
  ['avatar-4-ink', ['avatar-4-bg'], TEXT],
  // A toast's words on its fill, and on its button under the pointer; its button's outline, its
  // focus ring and the line of its time are in the words' colour too.
  ['toast-text', ['toast-bg', 'toast-hover'], TEXT],
  // The bar at the top, whose fill lets the page show through: the wordmark and a section under the
  // pointer, the other sections and their counts, the count of assets with a problem and that
  // of the inbox with a message near its time limit or past it, on that fill over the darkest and
  // over the lightest a page can hold. (The current section's words are on its own tint, above.)
  ['text', ['bar-darkest', 'bar-lightest'], TEXT],
  ['muted', ['bar-darkest', 'bar-lightest'], TEXT],
  ['danger', ['bar-darkest', 'bar-lightest'], TEXT],
  ['warn', ['bar-darkest', 'bar-lightest'], TEXT],
  // Graphics. The border of fields and buttons, on every fill it goes around (the surface for
  // fields, buttons and filter pills, raised for a menu, the warning's tint for the control of a
  // High priority) and on the ground, what is sunk and every soft tint they stand on. It is not
  // checked on the ground's glows: in light the ground itself leaves it barely 3:1, and any tint
  // over that takes it under. So whatever it outlines has a fill of its own, on which the border shows
  // wherever the control stands. A switch that is off is outlined in the secondary text's colour
  // instead, which shows on its track (below) and on every surface (above).
  ['field-line', ['bg', 'surface', 'raised', 'sunk', ...tints], GRAPHIC],
  // The focus ring of a section in the bar, on the bar's fill.
  ['accent', ['bar-darkest', 'bar-lightest'], GRAPHIC],
  // The add-on switch's knob and outline on its track, off; its knob, on.
  ['muted', ['line'], GRAPHIC],
  ['surface', ['accent'], GRAPHIC],
  // A measure's bar, on the asset's page and on a ticket: its fill, in each state's colour (or muted
  // without one, above), on its track; and a share's in the statistics, in the accent.
  ['accent', ['line'], GRAPHIC],
  ['warn', ['line'], GRAPHIC],
  ['danger', ['line'], GRAPHIC],
  // A chart's two series, on the card, on the slot under the pointer or the keyboard (--sunk), and in
  // the tooltip (--raised); the focus ring around a slot is the accent on the card, above.
  ['series-1', ['surface', 'sunk', 'raised'], GRAPHIC],
  ['series-2', ['surface', 'sunk', 'raised'], GRAPHIC],
  // The lines that mark a chart's values, and the one its columns stand on. Each value is written
  // beside its line, in the tooltip and in the chart's table, so nothing is read from them.
  ['chart-grid', ['surface'], GUIDE],
  ['chart-axis', ['surface', 'sunk'], GUIDE],
  // The shades of a week's grid, each apart from the one before it, from an empty cell's on: they
  // show where the most is, and how many each cell counts is in its tooltip and in the table. The
  // darkest is the first series, which shows on the card and on an empty cell as that does. The ring
  // of the cell shown is in the text's colour between two bands of the surface: text on it, above.
  ['heat-1', ['heat-0', 'surface'], SHADE],
  ['heat-2', ['heat-1'], SHADE],
  ['heat-3', ['heat-2'], SHADE],
  ['heat-4', ['heat-3'], SHADE],
]

export const themes = ['light', 'dark']

/** The custom properties of the first `:root` rule: name (without --) -> value as written. */
function declarations(css, errors) {
  const block = /^:root\s*\{([^}]*)\}/m.exec(css.replace(/\/\*[\s\S]*?\*\//g, ''))
  if (!block) {
    errors.push('no `:root { … }` rule at the start of a line')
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

/** A colour as [r, g, b], each 0 to 1. Throws with the reason when its value cannot be parsed. */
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
  throw new Error(`cannot parse "${value}" (a hex colour, light-dark(), var() or color-mix(in srgb, <colour> <n>%, <colour>))`)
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

/**
 * Measures the pairs given in a stylesheet's text, in both themes: what is wrong, a line each, and
 * how many pairs could be measured.
 */
export function check(css, toCheck) {
  const errors = []
  const tokens = declarations(css, errors)
  let checked = 0
  for (const theme of themes) {
    for (const [foreground, backgrounds, minimum] of toCheck) {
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
          errors.push(`${theme}: --${foreground} on --${background} is ${contrast.toFixed(2)}:1, below ${minimum}:1 for ${kinds.get(minimum)}`)
        }
      }
    }
  }
  return { errors, checked }
}
