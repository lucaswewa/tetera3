// The app's types of a panel, held to `tetera-ui-api`'s schema (ADR-0011): each kind, in the
// schema's order, and each field the renderers read; the conditions and the spans; and a served
// value read as a panel, what can't be drawn left out.
import { describe, expect, it } from 'vitest'
import { holds } from './condition'
import { FIELDS, KINDS, keyOf, readPanel, type Condition, type Element } from './types'

/** A part of the schema, as JSON. */
interface Schema {
  readonly $ref?: string
  readonly properties?: Readonly<Record<string, Schema & { readonly const?: unknown }>>
  readonly required?: readonly string[]
  readonly oneOf?: readonly Schema[]
}

const files = import.meta.glob<{ $defs: Record<string, Schema> } & Schema>(
  '../../../crates/tetera-ui-api/schema/panel.schema.json',
  { eager: true, import: 'default' },
)
const schema = Object.values(files)[0]!
const defs = schema.$defs

/** Each kind of element the schema has, in its order: its name, and its definition's. */
const variants = (defs.Element?.oneOf ?? []).map((variant) => ({
  kind: String(variant.properties?.kind?.const),
  def: defs[variant.$ref?.replace('#/$defs/', '') ?? ''],
}))

describe('the panel’s schema', () => {
  it('is found, with its elements', () => {
    expect(schema.required).toEqual(['elements'])
    expect(variants.length).toBeGreaterThan(0)
  })

  it('has the kinds the app draws, in the same order', () => {
    expect(variants.map((v) => v.kind)).toEqual(KINDS)
  })

  it('has, for each kind, the fields the app reads, and no others', () => {
    for (const { kind, def } of variants) {
      const fields = Object.keys(def?.properties ?? {}).sort()
      expect(fields, kind).toEqual([...(FIELDS[kind as keyof typeof FIELDS] ?? [])].sort())
    }
    expect(Object.keys(defs.Element?.properties ?? {}), 'what every element has').toEqual(['when'])
  })

  it('has the conditions the app decides, each by its one key', () => {
    const keys = (defs.Condition?.oneOf ?? []).map((shape) => shape.required)
    expect(keys).toEqual([['equals'], ['one_of'], ['all'], ['any'], ['not']])
    // Each decides as its word says, so none is one the app passes over as unknown.
    const value = () => 'manual'
    const shapes: [Condition, boolean][] = [
      [{ equals: { property: 'mode', value: 'auto' } }, false],
      [{ one_of: { property: 'mode', values: ['auto'] } }, false],
      [{ all: [{ equals: { property: 'mode', value: 'auto' } }] }, false],
      [{ any: [{ equals: { property: 'mode', value: 'auto' } }] }, false],
      [{ not: { equals: { property: 'mode', value: 'manual' } } }, false],
    ]
    for (const [condition, expected] of shapes) expect(holds(condition, value)).toBe(expected)
  })

  it('has spans of text with emphasis and a link, as the app draws them', () => {
    expect(Object.keys(defs.Span?.properties ?? {})).toEqual(['text', 'bold', 'italic', 'href'])
  })
})

describe('a served value, read as a panel', () => {
  it('is a panel only as an object with its elements', () => {
    for (const value of [null, 3, 'panel', [], {}, { elements: {} }]) {
      expect(readPanel(value), JSON.stringify(value)).toBeUndefined()
    }
    expect(readPanel({ elements: [] })).toEqual({ elements: [] })
  })

  it('leaves out an element that isn’t an object with a kind, in a group too', () => {
    const value = {
      elements: [
        3,
        null,
        { label: 'no kind' },
        { kind: 'help', text: [{ text: 'Hi' }] },
        { kind: 'group', elements: [[], { kind: 7 }, { kind: 'stream' }] },
        { kind: 'group', elements: 'none' },
        { kind: 'gauge', needle: true },
      ],
    }
    expect(readPanel(value)).toEqual({
      elements: [
        { kind: 'help', text: [{ text: 'Hi' }] },
        { kind: 'group', elements: [{ kind: 'stream' }] },
        { kind: 'group', elements: [] },
        { kind: 'gauge', needle: true },
      ],
    })
  })
})

describe('an element’s key', () => {
  it('changes with the element; a group’s, with itself and not with its elements', () => {
    const toggle: Element = { kind: 'toggle', property: 'flip', label: 'Flip' }
    expect(keyOf(toggle, 0)).toBe(keyOf({ ...toggle }, 0))
    expect(keyOf(toggle, 0)).not.toBe(keyOf({ ...toggle, label: 'Mirror' }, 0))
    expect(keyOf(toggle, 0)).not.toBe(keyOf(toggle, 1))
    const group: Element = { kind: 'group', title: 'Image', elements: [toggle] }
    expect(keyOf(group, 0)).toBe(keyOf({ ...group, elements: [] }, 0))
    expect(keyOf(group, 0)).not.toBe(keyOf({ ...group, fold: 'closed' }, 0))
  })
})
