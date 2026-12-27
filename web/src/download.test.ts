import { expect, test } from 'vitest'
import { nameOfFile } from './download'

test('a file has the name the core gives it, else one of its own', () => {
  const name = 'tickets_2026-03-01_2026-03-31.csv'
  expect(nameOfFile(`attachment; filename="${name}"`, 'tickets.csv')).toBe(name)
  expect(nameOfFile('attachment', 'tickets.csv')).toBe('tickets.csv')
  expect(nameOfFile(null, 'tickets.csv')).toBe('tickets.csv')
})
