// What a panel's elements say: the links a panel may make (`tetera-ui-api`'s cases), values
// and outputs in words, and a duration in its parts and in words.
import { describe, expect, it } from 'vitest'
import { durationWords, joinDuration, splitDuration } from './duration'
import { formatValue, isWebLink, outputWords } from './format'

describe('a link', () => {
  it('is made only to an http or https URL with a host (tetera-ui-api’s cases)', () => {
    const cases: [string, boolean][] = [
      ['https://example.org/a?b#c', true],
      ['HTTP://example.org', true],
      ['javascript:alert(1)', false],
      ['ftp://example.org', false],
      ['https:///path', false],
      ['https://example.org/a b', false],
      ['https://example.org/\u0007', false],
      ['/relative', false],
      ['', false],
    ]
    for (const [href, made] of cases) expect(isWebLink(href), href).toBe(made)
  })
})

describe('a value in words', () => {
  it('is a number with its decimal places and unit, yes or no, text, or none', () => {
    expect(formatValue(12.5)).toBe('12.5')
    expect(formatValue(12.5, { unit: 'ms' })).toBe('12.5 ms')
    expect(formatValue(2, { unit: '°C', decimals: 2 })).toBe('2.00 °C')
    expect(formatValue(0.1 + 0.2, { decimals: 1 })).toBe('0.3')
    expect(formatValue(true)).toBe('Yes')
    expect(formatValue(false)).toBe('No')
    expect(formatValue('ready')).toBe('ready')
    expect(formatValue(null)).toBe('None')
  })

  it('is an object’s members and a list’s items each in words, and what is deeper as JSON', () => {
    expect(formatValue({ x: 10, y: 20 }, { unit: 'µm' })).toBe('x: 10 µm, y: 20 µm')
    expect(formatValue([1, 2, 3])).toBe('1, 2, 3')
    expect(formatValue({ at: { x: 1 }, on: true })).toBe('at: {"x":1}, on: Yes')
  })
})

describe('an action’s output in words', () => {
  it('is its text, its message, done for none, else its JSON', () => {
    expect(outputWords('Saved.')).toBe('Saved.')
    expect(outputWords({ message: 'In focus.', z: 3 })).toBe('In focus.')
    expect(outputWords(null)).toBe('Done.')
    expect(outputWords(undefined)).toBe('Done.')
    expect(outputWords({ frames: 2 })).toBe('{"frames":2}')
  })
})

describe('a duration', () => {
  it('is split into hours, minutes and seconds, and joined again (microscope’s cases)', () => {
    expect(splitDuration(3725.5)).toEqual({ hours: 1, minutes: 2, seconds: 5.5 })
    expect(splitDuration(0.3)).toEqual({ hours: 0, minutes: 0, seconds: 0.3 })
    expect(joinDuration({ hours: 1, minutes: 2, seconds: 5.5 })).toBe(3725.5)
    expect(joinDuration({ hours: 0, minutes: 0, seconds: 0.1 + 0.2 })).toBe(0.3)
    expect(joinDuration(splitDuration(86_399.25))).toBe(86_399.25)
  })

  it('is said in its parts that aren’t 0', () => {
    expect(durationWords(3725.5)).toBe('1 h 2 min 5.5 s')
    expect(durationWords(60)).toBe('1 min')
    expect(durationWords(0)).toBe('0 s')
  })
})
