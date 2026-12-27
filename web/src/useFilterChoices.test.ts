// When a filter's id reads as not found, and when its name is only not known yet.
import { describe, expect, it } from 'vitest'
import { Refused } from './api/client'
import { nameOf } from './useFilterChoices'

const customers = [{ id: 'c1', name: 'Brightfield' }]
const said = (data: typeof customers | null, error: unknown, id = 'c1') =>
  nameOf({ data, error }, id, (c) => c.name, 'not found')

describe('the name of what a filter narrows to', () => {
  it('is known once it is read, and kept when reading it again fails', () => {
    expect(said(customers, null)).toBe('Brightfield')
    expect(said(customers, new Refused(502, ''))).toBe('Brightfield')
  })

  it('is not found when nothing read has the id, or the core says that nothing has it', () => {
    expect(said(customers, null, 'c2')).toBe('not found')
    expect(said(null, new Refused(404, ''))).toBe('not found')
    expect(said(null, new Refused(400, ''))).toBe('not found')
  })

  it('is not known yet while it is read, and after a failure that says nothing of the id', () => {
    expect(said(null, null)).toBe('…')
    expect(said(null, new Refused(502, ''))).toBe('…')
    expect(said(null, new Refused(429, ''))).toBe('…')
    expect(said(null, new TypeError('Failed to fetch'))).toBe('…')
  })
})
