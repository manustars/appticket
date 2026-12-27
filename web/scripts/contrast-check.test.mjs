import { readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'
import { GRAPHIC, GUIDE, SHADE, TEXT, check, pairs, stylesheet } from './contrast-check.mjs'

// Two greys on white that WCAG's own examples sit between: #767676 is the lightest grey that
// reaches 4.5:1 on white, #777777 the first that does not.
const sheet = `
:root {
  --paper: light-dark(#ffffff, #000000);
  --ink: light-dark(#767676, #ffffff);
  --faint: light-dark(#777777, #ffffff);
  --words: var(--ink);
  --halfway: color-mix(in srgb, var(--paper) 50%, var(--ink));
  --named: light-dark(white, black);
}
`

describe('check', () => {
  it('passes a pair that reaches its minimum in both themes', () => {
    expect(check(sheet, [['ink', ['paper'], TEXT]])).toEqual({ errors: [], checked: 2 })
  })

  it('reports a pair below its minimum, in the theme where it is', () => {
    expect(check(sheet, [['faint', ['paper'], TEXT]]).errors).toEqual([
      'light: --faint on --paper is 4.48:1, below 4.5:1 for text',
    ])
  })

  it('holds graphics to 3:1 only', () => {
    expect(check(sheet, [['faint', ['paper'], GRAPHIC]]).errors).toEqual([])
  })

  it('asks a guiding line only to be seen', () => {
    expect(check(sheet, [['faint', ['paper'], GUIDE]]).errors).toEqual([])
    expect(check(sheet, [['paper', ['paper'], GUIDE]]).errors).toEqual([
      'light: --paper on --paper is 1.00:1, below 1.1:1 for guiding lines',
      'dark: --paper on --paper is 1.00:1, below 1.1:1 for guiding lines',
    ])
  })

  it('asks a shade to be told from the one before it', () => {
    expect(check(sheet, [['halfway', ['paper'], SHADE]]).errors).toEqual([])
    expect(check(sheet, [['ink', ['words'], SHADE]]).errors).toEqual([
      'light: --ink on --words is 1.00:1, below 1.3:1 for shades of a scale',
      'dark: --ink on --words is 1.00:1, below 1.3:1 for shades of a scale',
    ])
  })

  it('reports a pair that names a colour the stylesheet does not declare', () => {
    expect(check(sheet, [['ink', ['card'], TEXT]]).errors).toEqual([
      'light: --ink on --card: --card is not declared',
      'dark: --ink on --card: --card is not declared',
    ])
  })

  it('follows a colour that refers to another', () => {
    expect(check(sheet, [['words', ['paper'], TEXT]])).toEqual({ errors: [], checked: 2 })
  })

  // In light, halfway between white and #767676, a grey of 1.93:1 on white; in dark, halfway
  // between black and white, which passes on black.
  it('mixes two colours in the share given', () => {
    expect(check(sheet, [['halfway', ['paper'], TEXT]])).toEqual({
      errors: ['light: --halfway on --paper is 1.93:1, below 4.5:1 for text'],
      checked: 2,
    })
  })

  it('reports a colour whose value it cannot parse, and does not count its pair', () => {
    const { errors, checked } = check(sheet, [['named', ['paper'], TEXT]])
    expect(checked).toBe(0)
    expect(errors).toHaveLength(2)
    expect(errors[0]).toMatch(/^light: --named on --paper: cannot parse "white" /)
    expect(errors[1]).toMatch(/^dark: --named on --paper: cannot parse "black" /)
  })

  it('reports a stylesheet without the rule that holds the colours', () => {
    expect(check('body { color: #000000; }', []).errors).toEqual(['no `:root { … }` rule at the start of a line'])
  })
})

describe("the theme's stylesheet", () => {
  const theme = readFileSync(stylesheet, 'utf8')

  // Every pair listed is measured, in both themes, and the list holds each kind: text on the
  // ground, on the surface and on a soft tint, the words on a filled button, the border of
  // fields and buttons as a graphic on their fill, and a chart's series, lines and shades.
  it('passes with the pairs the build checks', () => {
    const { errors, checked } = check(theme, pairs)
    expect(errors).toEqual([])
    expect(checked).toBe(2 * pairs.reduce((sum, [, backgrounds]) => sum + backgrounds.length, 0))
    const listed = (foreground, background, minimum) =>
      pairs.some(([f, backgrounds, m]) => f === foreground && backgrounds.includes(background) && m === minimum)
    expect(listed('text', 'bg', TEXT)).toBe(true)
    expect(listed('muted', 'surface', TEXT)).toBe(true)
    expect(listed('text', 'accent-soft', TEXT)).toBe(true)
    expect(listed('on-accent', 'accent', TEXT)).toBe(true)
    expect(listed('field-line', 'surface', GRAPHIC)).toBe(true)
    expect(listed('series-1', 'surface', GRAPHIC)).toBe(true)
    expect(listed('series-2', 'surface', GRAPHIC)).toBe(true)
    expect(listed('chart-grid', 'surface', GUIDE)).toBe(true)
    expect(listed('chart-axis', 'surface', GUIDE)).toBe(true)
    expect(listed('heat-4', 'heat-3', SHADE)).toBe(true)
  })

  // With one more pair, a separating line as text on the surface, the same check fails, and says
  // the pair in each theme.
  it('fails with a pair below its minimum', () => {
    const { errors } = check(theme, [...pairs, ['line', ['surface'], TEXT]])
    expect(errors).toHaveLength(2)
    expect(errors[0]).toMatch(/^light: --line on --surface is \d+\.\d\d:1, below 4\.5:1 for text$/)
    expect(errors[1]).toMatch(/^dark: --line on --surface is \d+\.\d\d:1, below 4\.5:1 for text$/)
  })
})
