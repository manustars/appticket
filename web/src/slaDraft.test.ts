// The rules of the SLA editor: an SLA as the form holds it and back, what a working day is worth,
// what is put right before the core is asked, where a refusal shows, and another agent's change.
import { describe, expect, it } from 'vitest'
import type { DayOfCoverage, SlaContent } from './api/client'
import {
  contentOf, draftOf, emptyContent, firstContent, followSla, isBehind, placeOf, problemsOf, savedOver, saysTheSame, timeKinds,
  withClosedDay, worthOf, type SlaDraft, type Weekday,
} from './slaDraft'
import { priorities, week } from './slaWords'

const emptyDraft = draftOf(emptyContent)

const on = (days: readonly Weekday[], opens: string, closes: string): DayOfCoverage[] =>
  days.map((day) => ({ day, opens, closes }))
const office = on(week.slice(0, 5), '08:30', '18:00')
const none = { first_response: null, solution: null, at_all_hours: false }
const covering = (coverage: DayOfCoverage[]): SlaContent => ({
  coverage, national_holidays_closed: false, closed_days: [], times: { urgent: none, high: none, normal: none, low: none },
})
const withDraft = (changed: Partial<SlaDraft>): SlaDraft => ({ ...draftOf(firstContent), ...changed })
const withUrgent = (amount: string, atAllHours = false): SlaDraft => {
  const draft = draftOf(firstContent)
  return { ...draft, times: { ...draft.times, urgent: { ...draft.times.urgent, solution: { amount, unit: 'hours' }, at_all_hours: atAllHours } } }
}

describe('an SLA in the form', () => {
  it('goes in and comes out saying the same', () => {
    const content: SlaContent = {
      coverage: [...on(week.slice(0, 4), '08:30', '18:00'), ...on(['friday'], '08:30', '13:00'), ...on(['saturday'], '20:00', '00:00')],
      national_holidays_closed: true,
      closed_days: ['2027-06-29', '2027-08-16'],
      times: {
        urgent: { first_response: { amount: 30, unit: 'minutes' }, solution: null, at_all_hours: true },
        high: { first_response: null, solution: { amount: 8, unit: 'hours' }, at_all_hours: false },
        normal: { first_response: null, solution: { amount: 3, unit: 'working_days' }, at_all_hours: false },
        low: none,
      },
    }
    expect(contentOf(draftOf(content))).toEqual(content)
  })

  it('shares the hours most days have, and the others differ', () => {
    const { days, hours, own } = draftOf(covering([...on(['monday'], '09:00', '13:00'), ...on(['tuesday', 'thursday'], '08:30', '18:00')]))
    expect({ days, hours, own }).toEqual({
      days: ['monday', 'tuesday', 'thursday'],
      hours: { opens: '08:30', closes: '18:00' },
      own: { monday: { opens: '09:00', closes: '13:00' } },
    })
  })

  it('reads what the description of the API lets a request leave out as nothing', () => {
    expect(emptyDraft).toEqual(draftOf(covering([])))
  })

  it('leaves out a day without coverage, whatever its own hours were', () => {
    const draft = withDraft({ days: ['monday'], own: { friday: { opens: '08:30', closes: '13:00' } } })
    expect(contentOf(draft).coverage).toEqual(on(['monday'], '08:30', '18:00'))
  })

  it('is proposed first with example values', () => {
    expect(firstContent).toEqual({
      coverage: office,
      national_holidays_closed: true,
      closed_days: [],
      times: {
        urgent: { first_response: { amount: 30, unit: 'minutes' }, solution: { amount: 4, unit: 'hours' }, at_all_hours: false },
        high: { first_response: { amount: 1, unit: 'hours' }, solution: { amount: 8, unit: 'hours' }, at_all_hours: false },
        normal: { first_response: { amount: 4, unit: 'hours' }, solution: { amount: 3, unit: 'working_days' }, at_all_hours: false },
        low: { first_response: { amount: 1, unit: 'working_days' }, solution: { amount: 5, unit: 'working_days' }, at_all_hours: false },
      },
    })
  })
})

describe('whether two drafts say the same', () => {
  it('a day that differs, put back to the hours of the others', () => {
    const friday = (closes: string) => withDraft({ own: { friday: { opens: '08:30', closes } } })
    expect(saysTheSame(friday('13:00'), withDraft({}))).toBe(false)
    expect(saysTheSame(friday('18:00'), withDraft({}))).toBe(true)
  })

  it.each([['04', true], [' 4 ', true], ['5', false], ['', false], ['x', false]])('a time of 4 written "%s"', (amount, same) => {
    expect(saysTheSame(withUrgent(amount), withUrgent('4'))).toBe(same)
  })

  it('two numbers that cannot be sent are not the same', () => {
    expect(saysTheSame(withUrgent('x'), withUrgent('1.5'))).toBe(false)
  })
})

// The working days are those of the core's own table, a_working_day_is_the_longest_day_of_the_coverage
// in core/src/working_time/tests.rs: the two have to agree.
describe('what a working day and a week are worth', () => {
  const hours = (h: number, m = 0) => h * 60 + m
  it.each<[string, DayOfCoverage[], { day: number; week: number } | null]>([
    ['office hours', office, { day: hours(9, 30), week: hours(47, 30) }],
    ['a short Friday and a Saturday morning',
      [...office.slice(0, 4), ...on(['friday'], '08:30', '13:00'), ...on(['saturday'], '09:00', '12:00')],
      { day: hours(9, 30), week: hours(45, 30) }],
    ['every day, whole', on(week, '00:00', '00:00'), { day: hours(24), week: hours(168) }],
    ['one morning', on(['saturday'], '09:00', '12:00'), { day: hours(3), week: hours(3) }],
    ['an evening up to midnight', on(['monday'], '20:00', '00:00'), { day: hours(4), week: hours(4) }],
    ['no day', [], null],
    ['hours that close before they open', on(['monday'], '18:00', '08:30'), null],
    ['hours that close when they open', on(['monday'], '09:00', '09:00'), null],
    ['hours not typed yet', on(['monday'], '09:00', ''), null],
  ])('%s', (_, coverage, worth) => {
    expect(worthOf(coverage)).toEqual(worth)
  })
})

describe('what is put right before the core is asked', () => {
  it('nothing in the first SLA, nor in one with a name alone', () => {
    expect(problemsOf('Standard', draftOf(firstContent))).toEqual({})
    expect(problemsOf('Standard', emptyDraft)).toEqual({})
  })

  it('a name', () => {
    expect(problemsOf('  ', emptyDraft)).toEqual({ name: 'error.slaNameMissing' })
  })

  it('hours missing or the wrong way round, where they are typed', () => {
    const wrong = { opens: '18:00', closes: '08:30' }
    expect(problemsOf('Standard', { ...emptyDraft, days: ['monday'] })).toEqual({ coverage: 'slaEditor.hoursMissing' })
    expect(problemsOf('Standard', withDraft({ hours: wrong }))).toEqual({ coverage: 'error.dayClosesBeforeItOpens' })
    expect(problemsOf('Standard', withDraft({ own: { friday: wrong } }))).toEqual({ 'coverage.friday': 'error.dayClosesBeforeItOpens' })
  })

  it('not hours that no day has', () => {
    const wrong = { opens: '18:00', closes: '08:30' }
    expect(problemsOf('Standard', withDraft({ days: [], hours: wrong }))).toEqual({})
    expect(problemsOf('Standard', withDraft({ days: ['monday'], own: { friday: wrong } }))).toEqual({})
    expect(problemsOf('Standard', withDraft({ days: ['monday'], hours: wrong, own: { monday: { opens: '09:00', closes: '00:00' } } }))).toEqual({})
  })

  it.each([
    ['', undefined], ['4', undefined], ['0', 'error.slaTimeUnderOne'], ['-1', 'error.slaTimeUnderOne'],
    ['1.5', 'error.slaTimeUnderOne'], ['1e3', 'error.slaTimeUnderOne'], ['four', 'error.slaTimeUnderOne'],
    ['2147483647', undefined], ['2147483648', 'error.slaTimeTooFar'],
  ])('a time written "%s"', (amount, problem) => {
    expect(problemsOf('Standard', withUrgent(amount))['times.urgent.solution']).toBe(problem)
  })
})

describe('where a refusal of the core shows', () => {
  const draft = withDraft({ own: { friday: { opens: '08:30', closes: '13:00' } } })
  it('beside its field, whichever part of the SLA the core names', () => {
    const fields = [
      'name', 'closed_days', ...week.map((day) => `coverage.${day}`),
      ...priorities.flatMap((priority) => timeKinds.map((kind) => `times.${priority}.${kind}`)),
    ]
    expect(fields.filter((field) => placeOf(field, draft) === null)).toEqual([])
  })

  it.each([
    ['name', 'name'],
    ['closed_days', 'closed_days'],
    ['coverage.friday', 'coverage.friday'],
    ['coverage.monday', 'coverage'],
    ['times.urgent.first_response', 'times.urgent.first_response'],
    ['times.urgent.other', null],
    ['something_new', null],
    [null, null],
  ])('%s', (field, place) => {
    expect(placeOf(field, draft)).toBe(place)
  })
})

describe('an SLA another agent changes while it is edited', () => {
  const first = { id: 'v1', content: firstContent }
  const theirs = { id: 'v2', content: { ...firstContent, national_holidays_closed: false } }
  const mine = withUrgent('6')

  it('reads as it is now while nothing is edited', () => {
    expect(followSla(null, theirs)).toEqual({ draft: draftOf(theirs.content), changed: false, overtaken: false })
  })

  it('keeps the edits, and says so once it changed', () => {
    expect(followSla({ draft: mine, from: first }, first)).toEqual({ draft: mine, changed: true, overtaken: false })
    expect(followSla({ draft: mine, from: first }, theirs)).toEqual({ draft: mine, changed: true, overtaken: true })
  })

  it('gives way when the edits come to nothing', () => {
    const putBack = withDraft({ own: { friday: firstContent.coverage[4] } })
    expect(followSla({ draft: putBack, from: first }, first)).toEqual({ draft: putBack, changed: false, overtaken: false })
    expect(followSla({ draft: putBack, from: first }, theirs)).toEqual({ draft: draftOf(theirs.content), changed: false, overtaken: false })
  })

  it('has nothing left to save once it reads as edited, as after saving', () => {
    const saved = { id: 'v2', content: contentOf(mine) }
    expect(followSla({ draft: mine, from: first }, saved)).toEqual({ draft: draftOf(saved.content), changed: false, overtaken: false })
  })
})

describe('the other closed days', () => {
  it('stay in order, each once', () => {
    expect(withClosedDay(['2027-06-29', '2027-12-24'], '2027-08-16')).toEqual(['2027-06-29', '2027-08-16', '2027-12-24'])
    expect(withClosedDay(['2027-06-29'], '2027-06-29')).toBeNull()
  })
})

describe('what was saved, until the list says it', () => {
  it('is behind while the list says what was replaced, and not once it says anything else', () => {
    const saved = savedOver(null, 'v1', 'v2', 'the second')
    expect(saved.now).toBe('the second')
    expect(['v1', 'v2', 'another agent\'s'].map((id) => isBehind(saved, id))).toEqual([true, false, false])
  })

  it('holds over a list read between two saves', () => {
    const saved = savedOver(savedOver(null, 'v1', 'v2', 'the second'), 'v2', 'v3', 'the third')
    expect(saved.now).toBe('the third')
    expect(['v1', 'v2', 'v3'].map((id) => isBehind(saved, id))).toEqual([true, true, false])
  })

  it('is caught up with a name given back', () => {
    const saved = savedOver(savedOver(null, 'Standard', 'Premium', 'Premium'), 'Premium', 'Standard', 'Standard')
    expect(['Premium', 'Standard'].map((name) => isBehind(saved, name))).toEqual([true, false])
  })
})
