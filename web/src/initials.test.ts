// What an avatar shows of a name: its initials, and one of five tints that follows the name.
import { describe, expect, it } from 'vitest'
import { initials, tintOf, tintCount } from './initials'

describe('the initials of a name', () => {
  it.each([
    ['a first name and a family name', 'Nora Whitcombe', 'NW'],
    ['more than two words: the first and the last', 'Ana Maria de Souza', 'AS'],
    ['one word: its first letter alone', 'Brightfield', 'B'],
    ['lower case', 'nora whitcombe', 'NW'],
    ['space around and between', '  Nora   Whitcombe ', 'NW'],
    ['an address, when there is no name', 'nora@brightfield.test', 'N'],
    ['a word that starts with a sign', 'Nora (Oakmont)', 'NO'],
    ['a word without a letter or a digit is passed over', 'Nora - Whitcombe', 'NW'],
    ['a letter with its accent', 'Élodie Ørsted', 'ÉØ'],
    ['a letter written as a letter and a combining accent', 'E\u0301lodie Brun', 'ÉB'],
    ['a script without capitals', '田中 太郎', '田太'],
    ['a letter outside the basic plane', '𝒜da Lane', '𝒜L'],
    ['a number', 'Desk 4', 'D4'],
    ['nothing', '', ''],
    ['only signs', '— …', ''],
  ])('%s', (_, name, expected) => {
    expect(initials(name)).toBe(expected)
  })
})

describe('the tint of a name', () => {
  it('is one of five', () => {
    expect(tintCount).toBe(5)
  })

  // The code points of the name in small letters, added up, modulo five: n is 110, o 111, r 114,
  // a 97, 432 in all.
  it.each([
    ['Nora', 2],
    ['Norb', 3],
    ['Nord', 0],
    ['', 0],
  ])('%j has tint %i', (name, tint) => {
    expect(tintOf(name)).toBe(tint)
  })

  it('does not depend on capitals or on the space around the name', () => {
    expect(tintOf('  NORA ')).toBe(tintOf('Nora'))
  })
})
