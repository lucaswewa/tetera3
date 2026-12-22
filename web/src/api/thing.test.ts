// @vitest-environment node
// A Thing used through its description (ADR-0022): its properties, its observations sharing
// one stream, its events, and its streams' URLs.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { Client, LINGER } from './client'
import {
  ORIGIN,
  ROOT,
  describeThing,
  fakeServer,
  json,
  type FakeEventStream,
  type Received,
  type Route,
} from './testing'
import { consume } from './thing'

beforeEach(() => {
  vi.useFakeTimers({
    toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval', 'performance', 'Date'],
  })
})
afterEach(() => {
  vi.useRealTimers()
})

const tick = (ms = 0) => vi.advanceTimersByTimeAsync(ms)

const stage = describeThing(
  'stage',
  {
    properties: {
      position: { type: 'object', observable: true, readOnly: true },
      speed: { type: 'number', observable: true },
      step: { type: 'integer' },
    },
    actions: { move: { input: { type: 'object' } }, home: {} },
    events: { arrived: { data: { type: 'object' } }, alarm: { data: { type: 'string' } } },
    streams: ['preview'],
    binary: { frames: { type: 'object' } },
  },
  // Through Vite's proxy, the description's base is Vite's: never used.
  { origin: 'http://127.0.0.1:5080' },
)

function connect(routes: Record<string, Route> = {}) {
  const server = fakeServer(routes)
  const client = new Client({ root: ROOT, fetch: server.fetch })
  return { server, client, thing: consume(client, 'stage', stage) }
}

describe('properties', () => {
  it('reads, writes and resets a property at its form’s path, under the client’s root', async () => {
    const { server, thing } = connect({
      'GET /api/v1/stage/step': 5,
      'PUT /api/v1/stage/step': () => new Response(null, { status: 201 }),
      'POST /api/v1/stage/step/reset': () => json(null),
    })
    expect(await thing.readProperty('step')).toBe(5)
    await thing.writeProperty('step', 7)
    await thing.resetProperty('step')
    expect(server.received.map((r) => `${r.method} ${r.url.href} ${r.body ?? ''}`)).toEqual([
      `GET ${ORIGIN}/api/v1/stage/step `,
      `PUT ${ORIGIN}/api/v1/stage/step 7`,
      `POST ${ORIGIN}/api/v1/stage/step/reset `,
    ])
  })

  it('reads all, and writes several, at the Thing’s own forms', async () => {
    const { server, thing } = connect({
      'GET /api/v1/stage/properties': { step: 1, speed: 2 },
      'PUT /api/v1/stage/properties': () => new Response(null, { status: 204 }),
    })
    expect(await thing.readAllProperties()).toEqual({ step: 1, speed: 2 })
    await thing.writeMultipleProperties({ step: 3 })
    expect(server.received[1]!.body).toBe('{"step":3}')
  })

  it('refuses what the description lacks, saying what', async () => {
    const { thing } = connect()
    await expect(thing.writeProperty('position', 1)).rejects.toThrow(
      'stage has no writeproperty form for property "position"',
    )
    await expect(thing.readProperty('nothing')).rejects.toThrow('no readproperty form')
    expect(() => thing.observeProperty('step', () => undefined)).toThrow('no observeproperty')
    expect(() => thing.streamUrl('other')).toThrow('stage has no stream "other"')
    expect(thing.hasProperty('step') && !thing.hasProperty('nothing')).toBe(true)
    expect(thing.hasAction('move') && !thing.hasAction('nothing')).toBe(true)
  })
})

describe('observation', () => {
  function observed() {
    const streams: FakeEventStream[] = []
    const routes = {
      'GET /api/v1/stage/properties': (r: Received) => {
        const stream = connected.server.eventStream(r)
        streams.push(stream)
        return stream.response
      },
      'GET /api/v1/stage/events': (r: Received) => {
        const stream = connected.server.eventStream(r)
        streams.push(stream)
        return stream.response
      },
    }
    const connected = connect(routes)
    return { ...connected, streams }
  }

  it('shares the Thing’s one stream among its properties’ observers', async () => {
    const { server, thing, streams } = observed()
    const positions: unknown[] = []
    const speeds: unknown[] = []
    const changes: [string, unknown][] = []
    const opened: string[] = []
    const leave = [
      thing.observeProperty('position', (v) => positions.push(v), {
        onOpen: () => opened.push('position'),
      }),
      thing.observeProperty('speed', (v) => speeds.push(v)),
      thing.observeProperties((name, value) => changes.push([name, value])),
    ]
    await tick()
    streams[0]!.send({ x: 1 }, 'position', '1')
    streams[0]!.send(3, 'speed', '2')
    streams[0]!.raw('event: speed\ndata: not JSON\n\n')
    await tick()
    expect(server.received.map((r) => r.url.pathname)).toEqual(['/api/v1/stage/properties'])
    expect(positions).toEqual([{ x: 1 }])
    expect(speeds).toEqual([3])
    expect(changes).toEqual([
      ['position', { x: 1 }],
      ['speed', 3],
    ])
    expect(opened).toEqual(['position'])
    for (const one of leave) one()
    await tick(LINGER)
    expect(streams[0]!.open).toBe(false)
  })

  it('stops an observation when its signal aborts', async () => {
    const { thing, streams } = observed()
    const controller = new AbortController()
    const values: unknown[] = []
    thing.observeProperty('speed', (v) => values.push(v), { signal: controller.signal })
    await tick()
    controller.abort()
    streams[0]!.send(1, 'speed')
    await tick(LINGER)
    expect(values).toEqual([])
    expect(streams[0]!.open).toBe(false)
  })

  it('subscribes to events on the Thing’s one stream of them', async () => {
    const { server, thing, streams } = observed()
    const arrivals: unknown[] = []
    const all: [string, unknown][] = []
    thing.subscribeEvent('arrived', (data) => arrivals.push(data))
    thing.subscribeEvents((name, data) => all.push([name, data]))
    await tick()
    streams[0]!.send({ x: 2 }, 'arrived')
    streams[0]!.send('stalled', 'alarm')
    await tick()
    expect(server.received.map((r) => r.url.pathname)).toEqual(['/api/v1/stage/events'])
    expect(arrivals).toEqual([{ x: 2 }])
    expect(all).toEqual([
      ['arrived', { x: 2 }],
      ['alarm', 'stalled'],
    ])
  })

  it('uses a property’s own stream where the Thing has no shared one', async () => {
    const lone = describeThing('lone', { properties: { level: { observable: true } } })
    const forms = lone.forms!.filter((form) => form.subprotocol !== 'sse')
    let stream!: FakeEventStream
    const server = fakeServer({
      'GET /api/v1/lone/level': (r: Received) => (stream = server.eventStream(r)).response,
    })
    const client = new Client({ root: ROOT, fetch: server.fetch })
    const values: unknown[] = []
    consume(client, 'lone', { ...lone, forms }).observeProperty('level', (v) => values.push(v))
    await tick()
    stream.send(9)
    await tick()
    expect(values).toEqual([9])
  })
})

describe('streams’ URLs', () => {
  it('finds an MJPEG stream and a binary one in the links, under the client’s root', () => {
    const { thing } = connect()
    expect(thing.streamUrl('preview').href).toBe(`${ORIGIN}/api/v1/stage/preview`)
    expect(thing.binaryUrl('frames').href).toBe('ws://tetera.test/api/v1/stage/frames')
    expect(thing.binaryLink('frames').parameters).toEqual({ type: 'object' })
    const secure = new Client({ root: 'https://tetera.test/api/v1/' })
    expect(consume(secure, 'stage', stage).binaryUrl('frames').protocol).toBe('wss:')
  })
})
