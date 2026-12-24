import { readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'
import { GRAPHIC, TEXT, check, pairs, stylesheet } from './contrast-check.mjs'

// Two greys on white that WCAG's own examples sit between: #767676 is the lightest grey that
// reaches 4.5:1 on white, #777777 the first that does not.
const sheet = `
:root {
  --paper: light-dark(#ffffff, #000000);
  --ink: light-dark(#767676, #ffffff);
  --faint: light-dark(#777777, #ffffff);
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

  it('reports a pair that names a colour the stylesheet does not declare', () => {
    expect(check(sheet, [['ink', ['card'], TEXT]]).errors).toEqual([
      'light: --ink on --card: --card is not declared',
      'dark: --ink on --card: --card is not declared',
    ])
  })
})

describe("the theme's stylesheet", () => {
  const theme = readFileSync(stylesheet, 'utf8')

  it('passes with the pairs the build checks', () => {
    expect(check(theme, pairs).errors).toEqual([])
  })

  // What `npm run build` runs first: one more pair, a separating line read as text on the surface,
  // and it stops there.
  it('fails with a pair that cannot be read', () => {
    const { errors } = check(theme, [...pairs, ['line', ['surface'], TEXT]])
    expect(errors).toHaveLength(2)
    expect(errors[0]).toMatch(/^light: --line on --surface is \d+\.\d\d:1, below 4\.5:1 for text$/)
    expect(errors[1]).toMatch(/^dark: --line on --surface is \d+\.\d\d:1, below 4\.5:1 for text$/)
  })
})
