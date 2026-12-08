// How live details read in English and in Italian (ADR 0018): each unit and its edges, bars, how
// long ago an instant is, and when a value is old enough to say when it was read.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { DetailMeasure } from './api/client'
import { agedLike, isStale, panelAge, readMeasure, relativeTime } from './liveFormat'

// A browser that names no language, so that each language formats in its default variant (en-GB
// for English) whatever the machine running the tests speaks.
beforeEach(() => {
  vi.stubGlobal('navigator', { languages: [], language: '' })
})
afterEach(() => {
  vi.unstubAllGlobals()
})

const now = Date.parse('2026-12-09T12:00:00Z')
const second = 1000
const minute = 60 * second
const hour = 60 * minute
const day = 24 * hour

/** The instant `ms` before now. */
const ago = (ms: number) => new Date(now - ms).toISOString()

const measure = (value: number, unit: DetailMeasure['unit'], max?: number): DetailMeasure => ({
  label: { en: 'A measure' },
  value,
  unit,
  max,
})

const GB = 1024 ** 3

describe('a size in bytes', () => {
  it.each([
    ['0 bytes', '0 B', '0 B', 0],
    ['1023 bytes', '1,023 B', '1023 B', 1023],
    ['1024 bytes', '1 KB', '1 KB', 1024],
    ['1.5 MiB', '1.5 MB', '1,5 MB', 1.5 * 1024 ** 2],
    // A 4 TB disk, as Zabbix reads it.
    ['4000787030016 bytes', '3.64 TB', '3,64 TB', 4000787030016],
    ['1023.99 GiB', '1,023.99 GB', '1023,99 GB', 1023.99 * GB],
    // Once rounded it would read 1,024 GB.
    ['1023.999 GiB', '1 TB', '1 TB', 1023.999 * GB],
    ['1 PiB', '1 PB', '1 PB', 1024 ** 5],
  ])('%s reads %s and %s', (_, en, italian, value) => {
    expect(readMeasure(measure(value, 'bytes'), 'en').value).toBe(en)
    expect(readMeasure(measure(value, 'bytes'), 'it').value).toBe(italian)
  })

  it('with a maximum is a bar that says how full it is', () => {
    const m = measure(125 * GB, 'bytes', 500 * GB)
    expect(readMeasure(m, 'en')).toEqual({ value: '125 GB', max: '500 GB', fill: 0.25, share: '25%' })
    expect(readMeasure(m, 'it')).toEqual({ value: '125 GB', max: '500 GB', fill: 0.25, share: '25%' })
  })

  it('without a maximum is no bar', () => {
    expect(readMeasure(measure(GB, 'bytes'), 'en')).toEqual({ value: '1 GB', max: null, fill: null, share: null })
  })
})

describe('a bit rate', () => {
  it.each([
    [999, '999 bps', '999 bps'],
    [1000, '1 Kbps', '1 Kbps'],
    [1_500_000, '1.5 Mbps', '1,5 Mbps'],
    // In base 1000: once rounded it would read 1,000 Kbps.
    [999_999, '1 Mbps', '1 Mbps'],
    [2.5e12, '2.5 Tbps', '2,5 Tbps'],
  ])('%d reads %s and %s', (value, en, italian) => {
    expect(readMeasure(measure(value, 'bits_per_second'), 'en').value).toBe(en)
    expect(readMeasure(measure(value, 'bits_per_second'), 'it').value).toBe(italian)
  })
})

describe('a percentage', () => {
  it('is a bar out of 100 without a maximum, which it does not repeat', () => {
    expect(readMeasure(measure(45.5, 'percent'), 'en')).toEqual({ value: '45.5%', max: null, fill: 0.455, share: null })
    expect(readMeasure(measure(45.5, 'percent'), 'it')).toEqual({ value: '45,5%', max: null, fill: 0.455, share: null })
  })

  it('shows a maximum other than 100', () => {
    expect(readMeasure(measure(40, 'percent', 80), 'en')).toEqual({ value: '40%', max: '80%', fill: 0.5, share: null })
  })

  it('fills none of the bar below 0 and all of it above the maximum', () => {
    expect(readMeasure(measure(-5, 'percent'), 'en').fill).toBe(0)
    expect(readMeasure(measure(120, 'percent'), 'en').fill).toBe(1)
  })
})

describe('a temperature', () => {
  it('reads in degrees Celsius to one decimal', () => {
    expect(readMeasure(measure(21.46, 'celsius'), 'en')).toEqual({ value: '21.5°C', max: null, fill: null, share: null })
    expect(readMeasure(measure(21.46, 'celsius'), 'it').value).toBe('21,5 °C')
  })
})

describe('a speed in rpm', () => {
  it('reads as a number of rpm', () => {
    expect(readMeasure(measure(1200, 'rpm'), 'en').value).toBe('1,200 rpm')
    expect(readMeasure(measure(1200, 'rpm'), 'it').value).toBe('1200 rpm')
    expect(readMeasure(measure(12000, 'rpm'), 'it').value).toBe('12.000 rpm')
  })

  it('with a maximum is a bar that says how full it is', () => {
    expect(readMeasure(measure(1200, 'rpm', 4800), 'en')).toEqual({
      value: '1,200 rpm',
      max: '4,800 rpm',
      fill: 0.25,
      share: '25%',
    })
    expect(readMeasure(measure(1200, 'rpm', 4800), 'it')).toEqual({
      value: '1200 rpm',
      max: '4800 rpm',
      fill: 0.25,
      share: '25%',
    })
  })
})

describe('a unit the add-on names', () => {
  it('follows the number as written', () => {
    expect(readMeasure(measure(1234.5, { text: 'pages' }), 'en').value).toBe('1,234.5 pages')
    expect(readMeasure(measure(1234.5, { text: 'pages' }), 'it').value).toBe('1234,5 pages')
  })

  it('fills none of the bar below 0 and all of it above the maximum', () => {
    expect(readMeasure(measure(-3, { text: 'jobs' }, 10), 'en').fill).toBe(0)
    expect(readMeasure(measure(15, { text: 'jobs' }, 10), 'en').fill).toBe(1)
  })
})

describe('how long ago an instant is', () => {
  it.each([
    ['0 seconds', 'now', 'ora', 0],
    ['59 seconds', 'now', 'ora', 59 * second],
    ['1 minute', '1 minute ago', '1 minuto fa', minute],
    ['59 minutes 59 seconds', '59 minutes ago', '59 minuti fa', 59 * minute + 59 * second],
    ['1 hour', '1 hour ago', '1 ora fa', hour],
    // Never "yesterday", which a day and a half ago is not.
    ['36 hours', '36 hours ago', '36 ore fa', 36 * hour],
    ['48 hours less a second', '47 hours ago', '47 ore fa', 48 * hour - second],
    ['48 hours', '2 days ago', '2 giorni fa', 48 * hour],
    // Whole units: 16 days and 20 hours is 16 days.
    ['16 days 20 hours', '16 days ago', '16 giorni fa', 16 * day + 20 * hour],
    ['730 days', '730 days ago', '730 giorni fa', 730 * day],
    ['731 days', '2 years ago', '2 anni fa', 731 * day],
    ['3653 days', '10 years ago', '10 anni fa', 3653 * day],
  ])('%s ago reads %s and %s', (_, en, italian, ms) => {
    expect(relativeTime(ago(ms), now, 'en')).toBe(en)
    expect(relativeTime(ago(ms), now, 'it')).toBe(italian)
  })

  it('reads now when it is ahead of now, as from an add-on whose clock runs ahead', () => {
    expect(relativeTime(ago(-5 * minute), now, 'en')).toBe('now')
    expect(relativeTime(ago(-5 * minute), now, 'it')).toBe('ora')
  })
})

describe('whether a value is old enough to say when it was read', () => {
  it('is after 15 minutes', () => {
    expect(isStale(ago(15 * minute), now)).toBe(false)
    expect(isStale(ago(15 * minute + second), now)).toBe(true)
  })

  it('is not for a value read now, nor for one ahead of now', () => {
    expect(isStale(null, now)).toBe(false)
    expect(isStale(undefined, now)).toBe(false)
    expect(isStale(ago(-day), now)).toBe(false)
  })
})

describe("the age an add-on's panel says once", () => {
  it('is the one more than half of its values share, to the minute as shown', () => {
    const first = ago(25 * minute)
    expect(panelAge([first, ago(25 * minute + 30 * second), null], now, 'en')).toEqual({
      at: first,
      shown: '25 minutes ago',
    })
    expect(panelAge([first, ago(25 * minute + 30 * second), null], now, 'it')).toEqual({
      at: first,
      shown: '25 minuti fa',
    })
  })

  it('is none when only half of the values share it', () => {
    expect(panelAge([ago(25 * minute), ago(25 * minute), null, null], now, 'en')).toBeNull()
  })

  it('is none for a single value', () => {
    expect(panelAge([ago(25 * minute)], now, 'en')).toBeNull()
  })

  it('is none when the values are too recent to say when they were read', () => {
    expect(panelAge([ago(5 * minute), ago(5 * minute), ago(5 * minute)], now, 'en')).toBeNull()
  })

  it('tells apart a value whose age, as shown, differs', () => {
    expect(agedLike(ago(25 * minute + 10 * second), '25 minutes ago', now, 'en')).toBe(true)
    expect(agedLike(ago(26 * minute), '25 minutes ago', now, 'en')).toBe(false)
    expect(agedLike(null, '25 minutes ago', now, 'en')).toBe(false)
    expect(agedLike(null, 'ora', now, 'it')).toBe(true)
  })
})
