// @vitest-environment node
// The typed facades (ADR-0022): their names and types read from a fixture of the document, a
// Thing's names never taken for another's, and each call going to its form. The types are held
// by the typecheck, `npm run typecheck`, which reads this file too.
import { afterEach, beforeEach, describe, expect, expectTypeOf, it, vi } from 'vitest'
import { Client } from './client'
import { ROOT, describeThing, fakeServer, invocationRecord, json, type Received } from './testing'
import { consume } from './thing'
import type { Fixture } from './typed.fixture'
import {
  TypedThing,
  type ActionName,
  type EventName,
  type InputOf,
  type OutputOf,
  type PropertyName,
  type ResettableName,
  type ThingName,
  type ValueOf,
  type WritableName,
} from './typed'

beforeEach(() => {
  vi.useFakeTimers({
    toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval', 'performance', 'Date'],
  })
})
afterEach(() => {
  vi.useRealTimers()
})

const tick = (ms = 0) => vi.advanceTimersByTimeAsync(ms)

describe('the names', () => {
  it('are each Thing’s own, never another’s whose name begins alike', () => {
    expectTypeOf<ThingName<Fixture>>().toEqualTypeOf<'stage' | 'camera' | 'camera_stage_mapping'>()
    expectTypeOf<PropertyName<'camera', Fixture>>().toEqualTypeOf<'exposure'>()
    expectTypeOf<ActionName<'camera', Fixture>>().toEqualTypeOf<'capture'>()
    expectTypeOf<PropertyName<'camera_stage_mapping', Fixture>>().toEqualTypeOf<'matrix'>()
    expectTypeOf<PropertyName<'stage', Fixture>>().toEqualTypeOf<'position' | 'speed'>()
    expectTypeOf<ActionName<'stage', Fixture>>().toEqualTypeOf<'move' | 'home'>()
    expectTypeOf<EventName<'stage', Fixture>>().toEqualTypeOf<'arrived'>()
  })

  it('know which properties can be written, and reset', () => {
    expectTypeOf<WritableName<'stage', Fixture>>().toEqualTypeOf<'speed'>()
    expectTypeOf<ResettableName<'stage', Fixture>>().toEqualTypeOf<'speed'>()
    expectTypeOf<WritableName<'camera_stage_mapping', Fixture>>().toEqualTypeOf<'matrix'>()
  })

  it('give each value, input and output its schema’s type', () => {
    expectTypeOf<ValueOf<'stage', 'position', Fixture>>().toEqualTypeOf<{ x: number; y: number }>()
    expectTypeOf<InputOf<'stage', 'move', Fixture>>().toEqualTypeOf<{
      x: number
      y: number
      relative?: boolean
    }>()
    expectTypeOf<OutputOf<'camera', 'capture', Fixture>>().toEqualTypeOf<string>()
  })
})

const stage = describeThing('stage', {
  properties: {
    position: { type: 'object', observable: true, readOnly: true },
    speed: { type: 'number', observable: true },
  },
  actions: { move: { input: { type: 'object' } }, home: {} },
  events: { arrived: { data: { type: 'object' } } },
})

function typed() {
  const server = fakeServer({
    'GET /api/v1/stage/position': { x: 1, y: 2 },
    'PUT /api/v1/stage/speed': () => new Response(null, { status: 201 }),
    'POST /api/v1/stage/speed/reset': () => json(null),
    'POST /api/v1/stage/move': () =>
      json(invocationRecord('m', 'completed', { output: { x: 3, y: 4 } }), 201),
    'POST /api/v1/stage/home': () => json(invocationRecord('h', 'completed'), 201),
    'GET /api/v1/stage/events': (r: Received) => {
      const stream = server.eventStream(r)
      stream.send({ x: 5, y: 6 }, 'arrived')
      return stream.response
    },
  })
  const client = new Client({ root: ROOT, fetch: server.fetch })
  return { server, thing: new TypedThing<'stage', Fixture>(consume(client, 'stage', stage)) }
}

describe('a typed Thing', () => {
  it('reads, writes and resets, each at its form', async () => {
    const { server, thing } = typed()
    const position = await thing.read('position')
    expectTypeOf(position).toEqualTypeOf<{ x: number; y: number }>()
    expect(position).toEqual({ x: 1, y: 2 })
    await thing.write('speed', 2.5)
    await thing.reset('speed')
    // @ts-expect-error: the position is only read.
    await thing.write('position', { x: 0, y: 0 }).catch(() => undefined)
    // @ts-expect-error: the speed is a number.
    await thing.write('speed', 'fast').catch(() => undefined)
    // @ts-expect-error: the stage has no exposure, the camera has.
    await thing.read('exposure').catch(() => undefined)
    expect(server.received.slice(0, 3).map((r) => `${r.method} ${r.url.pathname}`)).toEqual([
      'GET /api/v1/stage/position',
      'PUT /api/v1/stage/speed',
      'POST /api/v1/stage/speed/reset',
    ])
  })

  it('runs an action with its input, which may be left out where it takes none', async () => {
    const { server, thing } = typed()
    const moved = await thing.run('move', { x: 3, y: 4 })
    expectTypeOf(moved).toEqualTypeOf<{ x: number; y: number }>()
    expect(moved).toEqual({ x: 3, y: 4 })
    expect(await thing.run('home')).toBeNull()
    // @ts-expect-error: moving needs where to.
    await thing.run('move').catch(() => undefined)
    const invocation = await thing.invoke('move', { x: 1, y: 1, relative: true })
    expectTypeOf(invocation.output).returns.resolves.toEqualTypeOf<{ x: number; y: number }>()
    expect(server.requests('POST /api/v1/stage/move').map((r) => r.body)).toContain(
      '{"x":1,"y":1,"relative":true}',
    )
  })

  it('subscribes to an event, its data typed', async () => {
    const { thing } = typed()
    const arrivals: { x: number; y: number }[] = []
    const leave = thing.subscribe('arrived', (data) => arrivals.push(data))
    await tick()
    expect(arrivals).toEqual([{ x: 5, y: 6 }])
    leave()
  })
})
