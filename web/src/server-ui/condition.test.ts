// When an element shows (ADR-0011): conditions decided as `tetera-ui-api`'s `Condition::holds`
// decides them, its cases ported; values compared as JSON; and the properties a condition reads.
import { describe, expect, it } from 'vitest'
import { holds, reads, same } from './condition'
import type { Binding, Condition } from './types'

/** The values of the Rust tests' case: `mode` and `frames` of the panel's Thing, the stage's
 * `moving`; anything else isn't known, and reads as `null`. */
function values(binding: Binding): unknown {
  if (binding.thing === undefined || binding.thing === null) {
    if (binding.property === 'mode') return 'manual'
    if (binding.property === 'frames') return 10
  }
  if (binding.thing === 'stage' && binding.property === 'moving') return true
  return null
}

const equals = (property: string, value: unknown, thing?: string): Condition => ({
  equals: { property, value, ...(thing === undefined ? {} : { thing }) },
})

describe('a condition', () => {
  it('holds as it says (tetera-ui-api’s cases)', () => {
    const cases: [Condition, boolean][] = [
      [equals('mode', 'manual'), true],
      [equals('mode', 'auto'), false],
      [{ not: equals('mode', 'auto') }, true],
      [equals('frames', 10.0), true],
      [equals('moving', true, 'stage'), true],
      [equals('moving', true), false],
      [equals('unknown', null), true],
      [{ one_of: { property: 'mode', values: ['auto', 'manual'] } }, true],
      [{ one_of: { property: 'mode', values: ['auto', 'off'] } }, false],
      [{ all: [equals('mode', 'manual'), equals('frames', 9)] }, false],
      [{ any: [equals('mode', 'auto'), equals('frames', 10)] }, true],
      [{ all: [equals('mode', 'manual'), equals('frames', 10), { not: equals('x', 1) }] }, true],
    ]
    for (const [condition, expected] of cases) {
      expect(holds(condition, values), JSON.stringify(condition)).toBe(expected)
    }
  })

  it('holds when it is of a shape this app doesn’t know, so a newer service’s element shows', () => {
    for (const shape of [{ later: { property: 'mode' } }, {}, { equals: 3 }, { all: 'none' }]) {
      expect(holds(shape as unknown as Condition, values), JSON.stringify(shape)).toBe(true)
    }
    expect(holds({ not: { later: true } } as unknown as Condition, values)).toBe(false)
  })

  it('names the properties it reads, each once, in order', () => {
    const condition: Condition = {
      any: [
        equals('mode', 'auto'),
        { not: equals('moving', true, 'stage') },
        { all: [equals('mode', 'manual'), { one_of: { property: 'frames', values: [1, 2] } }] },
      ],
    }
    expect(reads(condition)).toStrictEqual([
      { property: 'mode' },
      { thing: 'stage', property: 'moving' },
      { property: 'frames' },
    ])
  })
})

describe('two values', () => {
  it('are the same as JSON: numbers by value, lists in order, objects in any order', () => {
    expect(same(1, 1.0)).toBe(true)
    expect(same(undefined, null)).toBe(true)
    expect(same([1, 2], [1, 2])).toBe(true)
    expect(same([1, 2], [2, 1])).toBe(false)
    expect(same({ x: 1, y: [2] }, { y: [2], x: 1 })).toBe(true)
    expect(same({ x: 1 }, { x: 1, y: 2 })).toBe(false)
    expect(same({ x: undefined }, { y: undefined })).toBe(false)
    expect(same('1', 1)).toBe(false)
    expect(same([], {})).toBe(false)
  })
})
