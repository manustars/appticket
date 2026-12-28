// What of the window an old view that fades is drawn on.
import { expect, it } from 'vitest'
import { around } from './viewTransition'

it('is the window but for the boxes in front of it', () => {
  expect(around(800, 600, [])).toBe('path(evenodd, "M0 0h800v600h-800z")')
  expect(around(800, 600, [{ left: 0, top: 0, width: 800, height: 60 }, { left: 250.5, top: 540, width: 300, height: 44 }]))
    .toBe('path(evenodd, "M0 0h800v600h-800zM0 0h800v60h-800zM250.5 540h300v44h-300z")')
})
