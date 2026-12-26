// What a line of a ticket's asset says of one add-on, from its two answers: the read of the states of
// all its assets, which gives a summary, and the asset's own live details, which come later.
import { describe, expect, it } from 'vitest'
import { addonSays } from './addon'

const summary = { en: '3 problems, highest: High', it: '3 problemi, il più grave: Alta' }

describe('what an add-on says of an asset', () => {
  it('is its summary, in its state', () => {
    expect(addonSays({ state: 'problem', summary }, { state: 'problem' }))
      .toEqual({ state: 'problem', summary, answer: 'given' })
  })

  it('follows the live details when their state is another, without a summary of the old one', () => {
    expect(addonSays({ state: 'problem', summary }, { state: 'ok' }))
      .toEqual({ state: 'ok', summary: null, answer: 'given' })
  })

  it('is the state of the live details alone from an add-on that gives no states of all its assets', () => {
    expect(addonSays(undefined, { state: 'warning' })).toEqual({ state: 'warning', summary: null, answer: 'given' })
  })

  it('is what is known already while the live details are asked', () => {
    expect(addonSays({ state: 'ok', summary }, undefined)).toEqual({ state: 'ok', summary, answer: 'asked' })
    expect(addonSays(undefined, undefined)).toEqual({ state: null, summary: null, answer: 'asked' })
  })

  it('keeps what is known, and says that the live details did not come', () => {
    expect(addonSays({ state: 'warning', summary }, null)).toEqual({ state: 'warning', summary, answer: 'none' })
    expect(addonSays(undefined, null)).toEqual({ state: null, summary: null, answer: 'none' })
  })

  it('has no state when the add-on answered neither', () => {
    expect(addonSays({ state: 'no_answer', summary: null }, null)).toEqual({ state: null, summary: null, answer: 'none' })
  })

  it('takes the live details of an add-on that did not answer for all its assets in time', () => {
    expect(addonSays({ state: 'no_answer', summary: null }, { state: 'ok' }))
      .toEqual({ state: 'ok', summary: null, answer: 'given' })
  })
})
