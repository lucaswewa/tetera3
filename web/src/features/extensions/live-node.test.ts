// The live view's node (P2.17): a node's parameters drawn as a form where their schema is a plain
// object's, and written as JSON where it isn't; the form's values at first, from the node as the
// live view runs it or from the schema's defaults; the parameters the form gives; JSON read; a
// choice in words; and each problem the preview names in its refusal, by its parameter.
import { describe, expect, it } from 'vitest'
import { ApiError } from '../../api'
import { answered } from '../../api/errors'
import {
  choiceKey,
  formOf,
  parametersFrom,
  parametersOf,
  parametersSaid,
  problemsOf,
  startingValues,
  type Parameter,
} from './live-node'
import { NODES } from './testing'

const CROP = NODES[0]!.parameters

/** The preview's refusal of a choice, as teta-wot answers a value refused, with `message`. */
const refusal = (message: string) =>
  answered(422, {
    detail: [{ type: 'value_error', loc: ['body'], msg: `Value error, ${message}`, input: {} }],
  })

describe('a node’s form', () => {
  it('draws each parameter of a plain object’s schema, in its order, by its name', () => {
    expect(formOf(CROP)).toEqual([
      {
        name: 'x',
        label: 'X',
        hint: 'Its first column.',
        required: true,
        kind: 'number',
        whole: true,
        min: 0,
        max: undefined,
        initial: undefined,
      },
      expect.objectContaining({ name: 'y', label: 'Y' }),
      expect.objectContaining({ name: 'width', label: 'Width', hint: 'Its width.' }),
      expect.objectContaining({ name: 'height', label: 'Height' }),
    ])
  })

  it('draws numbers, switches, text and choices, with their titles and defaults', () => {
    const form = formOf({
      type: 'object',
      properties: {
        gain: { type: 'number', title: 'The gain', minimum: 0.5, maximum: 4, default: 1 },
        clip: { type: 'boolean', default: true },
        label_text: { type: 'string', default: 'cells' },
        mode: { enum: ['fast', 'fine', 2], default: 'fine' },
        only: { const: 'one' },
        maybe: { type: ['integer', 'null'] },
      },
      required: ['gain', 'maybe'],
    })
    expect(form).toEqual([
      expect.objectContaining({
        kind: 'number',
        label: 'The gain',
        whole: false,
        min: 0.5,
        max: 4,
        initial: 1,
        required: true,
      }),
      expect.objectContaining({ kind: 'boolean', label: 'Clip', initial: true, required: false }),
      expect.objectContaining({ kind: 'text', label: 'Label text', initial: 'cells' }),
      expect.objectContaining({ kind: 'choice', options: ['fast', 'fine', 2], initial: 'fine' }),
      expect.objectContaining({ kind: 'choice', options: ['one'], initial: undefined }),
      // A null allowed is a value left out.
      expect.objectContaining({ kind: 'number', whole: true, required: false }),
    ])
  })

  it('is none for a schema it can’t draw, and empty for a node that takes none', () => {
    expect(formOf(NODES[1]!.parameters)).toBeUndefined()
    expect(formOf({ oneOf: [{ type: 'object' }] })).toBeUndefined()
    expect(formOf({ type: 'array' })).toBeUndefined()
    expect(formOf({ type: 'object', properties: { at: { type: 'object' } } })).toBeUndefined()
    expect(formOf({ type: 'object', properties: { at: { anyOf: [] } } })).toBeUndefined()
    expect(formOf({ type: 'object', properties: { at: { enum: [] } } })).toBeUndefined()
    expect(formOf({ type: 'object', properties: { at: { enum: [{ x: 1 }] } } })).toBeUndefined()
    expect(formOf('a schema')).toBeUndefined()
    expect(formOf({})).toEqual([])
    expect(formOf(true)).toEqual([])
    expect(formOf({ type: 'object' })).toEqual([])
  })
})

describe('a form’s values', () => {
  const form = formOf({
    type: 'object',
    properties: {
      x: { type: 'integer', default: 3 },
      on: { type: 'boolean' },
      name: { type: 'string' },
      mode: { enum: ['fast', 'fine'] },
    },
    required: ['x'],
  })!

  it('are the node’s as the live view runs it, else the defaults, else none', () => {
    expect(startingValues(form)).toEqual({ x: 3, on: false, name: '', mode: '"fast"' })
    expect(startingValues(form, { x: 7, on: true, name: 'a', mode: 'fine' })).toEqual({
      x: 7,
      on: true,
      name: 'a',
      mode: '"fine"',
    })
    // A value given of another kind, or not a choice, is as if none were given.
    expect(startingValues(form, { x: 'seven', on: 1, mode: 'slow' })).toEqual({
      x: 3,
      on: false,
      name: '',
      mode: '"fast"',
    })
    const crop = formOf(CROP)!
    expect(Number.isNaN(startingValues(crop).x)).toBe(true)
  })

  it('give the parameters: a number given, a switch, a choice, text unless optional and empty', () => {
    expect(parametersOf(form, { x: 3, on: true, name: '', mode: '"fine"' })).toEqual({
      x: 3,
      on: true,
      mode: 'fine',
    })
    expect(parametersOf(form, { x: NaN, on: false, name: 'b', mode: '"nope"' })).toEqual({
      on: false,
      name: 'b',
    })
    const required: Parameter[] = [
      {
        name: 'name',
        label: 'Name',
        hint: undefined,
        required: true,
        kind: 'text',
        initial: undefined,
      },
    ]
    expect(parametersOf(required, { name: '' })).toEqual({ name: '' })
  })

  it('key a choice by its JSON, as a select’s value is text', () => {
    expect([choiceKey('fast'), choiceKey(2), choiceKey(true), choiceKey(null)]).toEqual([
      '"fast"',
      '2',
      'true',
      'null',
    ])
  })
})

describe('parameters as JSON', () => {
  it('are read as an object, empty for nothing written', () => {
    expect(parametersFrom('{"levels": [{"black": 0, "white": 4095}]}')).toEqual({
      parameters: { levels: [{ black: 0, white: 4095 }] },
    })
    expect(parametersFrom('  ')).toEqual({ parameters: {} })
  })

  it('say why what was written isn’t parameters', () => {
    expect(parametersFrom('{"levels": ')).toMatchObject({
      why: expect.stringMatching(/^This isn’t JSON: /),
    })
    expect(parametersFrom('[1, 2]')).toEqual({ why: 'The parameters are an object, as `{}`' })
    expect(parametersFrom('3')).toEqual({ why: 'The parameters are an object, as `{}`' })
  })
})

it('says a choice’s parameters in words', () => {
  expect(parametersSaid({ x: 0, y: 0, width: 640, height: 480 })).toBe(
    'x 0, y 0, width 640, height 480',
  )
  expect(parametersSaid({ mode: 'fast', levels: [{ black: 0 }] })).toBe(
    'mode fast, levels [{"black":0}]',
  )
  expect(parametersSaid({})).toBe('')
})

describe('the problems the preview names', () => {
  it('are each problem of its list, by the parameter it is at', () => {
    const error = refusal(
      'recipe `preview` has 3 problems: node `live`, parameters at `/x`: it is -1, less than its least, 0; node `live`, parameters at `/width`: it is missing; node `live`, parameters at `/z`: `z` isn’t one it takes: `height`, `width`, `x` or `y`',
    )
    expect(problemsOf(error)).toEqual([
      { parameter: 'x', words: 'it is -1, less than its least, 0' },
      { parameter: 'width', words: 'it is missing' },
      { parameter: 'z', words: '`z` isn’t one it takes: `height`, `width`, `x` or `y`' },
    ])
  })

  it('are one problem when only one, at a place inside a parameter, or at the whole', () => {
    const one = (problem: string) =>
      problemsOf(refusal(`recipe \`preview\` has 1 problem: ${problem}`))
    expect(one('node `live`, parameters at `/levels/0/black`: it is missing')).toEqual([
      { parameter: 'levels', words: 'it is missing' },
    ])
    expect(one('node `live`, parameters: it is 3, not an object')).toEqual([
      { parameter: undefined, words: 'it is 3, not an object' },
    ])
    expect(one('node `live`, parameters at ``: it is 3, not an object')).toEqual([
      { parameter: undefined, words: 'it is 3, not an object' },
    ])
    // The node itself, and one of its inputs: not a parameter's.
    expect(one('node `live`: `org.example.blur` may not run live')).toEqual([
      { parameter: undefined, words: '`org.example.blur` may not run live' },
    ])
    expect(one('node `live`: no node `no.such` is registered')).toEqual([
      { parameter: undefined, words: 'no node `no.such` is registered' },
    ])
    expect(one('node `live`, input `image`: nothing feeds it')).toEqual([
      { parameter: undefined, words: 'nothing feeds it' },
    ])
    // A pointer's escapes, `~1` for `/` and `~0` for `~`.
    expect(one('node `live`, parameters at `/a~1b~0`: no')).toEqual([
      { parameter: 'a/b~', words: 'no' },
    ])
  })

  it('are the refusal’s words when they aren’t a recipe’s list', () => {
    expect(problemsOf(refusal('no node `no.such` is registered'))).toEqual([
      { parameter: undefined, words: 'no node `no.such` is registered' },
    ])
  })

  it('are none for an error that isn’t a refusal of the choice', () => {
    expect(problemsOf(new ApiError('network', 'the service couldn’t be reached'))).toEqual([])
    expect(problemsOf(new Error('no'))).toEqual([])
    expect(problemsOf(new ApiError('invalid', 'the value is wrong'))).toEqual([
      { parameter: undefined, words: 'the value is wrong' },
    ])
  })
})
