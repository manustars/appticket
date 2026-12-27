import { expect, test } from 'vitest'
import { sightOf } from './topicTree'

test('a topic requesters see is shown to them', () => {
  expect(sightOf({ seen_by_requesters: true, requesters_see: true })).toBe('shown')
})

test('a topic with its own mark is hidden by it, whatever the topics above it', () => {
  expect(sightOf({ seen_by_requesters: false, requesters_see: false })).toBe('hidden')
})

test('a topic without a mark of its own is hidden with the one above it', () => {
  expect(sightOf({ seen_by_requesters: true, requesters_see: false })).toBe('hiddenAbove')
})
