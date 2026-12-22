// @vitest-environment node
// The Things kept up (ADR-0022), after Tetera's live Things: observed properties kept by their
// Thing's stream and read as it opens, others polled, writes shown at once, values gone stale,
// and nothing polled while the connection is away.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { Client, FIRST_RETRY, LINGER } from './client'
import { AFTER_EVENT, EVERY, LiveThing, SETTLE, STALE } from './live'
import {
  ROOT,
  describeThing,
  fakeServer,
  json,
  type FakeEventStream,
  type Received,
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

const stage = describeThing('stage', {
  properties: {
    position: { type: 'number', observable: true, readOnly: true },
    speed: { type: 'number', observable: true },
    step: { type: 'integer' },
    secret: { type: 'string', writeOnly: true },
  },
  events: { moved: { data: { type: 'number' } } },
})

/** An answer a test gives when it chooses. */
function deferred<T>() {
  let resolve!: (value: T) => void
  const promise = new Promise<T>((done) => (resolve = done))
  return { promise, resolve }
}

function live(values: Record<string, unknown> = { position: 1, speed: 2, step: 3 }) {
  const streams: Record<string, FakeEventStream[]> = { properties: [], events: [] }
  const server = fakeServer()
  for (const [name, value] of Object.entries(values)) {
    server.routes.set(`GET /api/v1/stage/${name}`, () => json(values[name] ?? value))
    server.routes.set(`PUT /api/v1/stage/${name}`, (r: Received) => {
      values[name] = JSON.parse(r.body!)
      return new Response(null, { status: 201 })
    })
  }
  for (const kind of ['properties', 'events']) {
    server.routes.set(`GET /api/v1/stage/${kind}`, (r: Received) => {
      const stream = server.eventStream(r)
      streams[kind]!.push(stream)
      return stream.response
    })
  }
  const client = new Client({ root: ROOT, fetch: server.fetch })
  const thing = new LiveThing(consume(client, 'stage', stage))
  const reads = (name: string) => server.requests(`GET /api/v1/stage/${name}`).length
  const changes = () => streams.properties!.at(-1)!
  const events = () => streams.events!.at(-1)!
  return { server, client, thing, values, streams, reads, changes, events }
}

describe('an observed property', () => {
  it('is read as its Thing’s stream opens, then kept by the stream alone', async () => {
    const { thing, reads, changes } = live()
    const leave = thing.follow('position')
    expect(thing.properties.position).toMatchObject({ known: false, value: undefined })
    await tick()
    expect(thing.properties.position).toMatchObject({ known: true, value: 1, stale: false })
    changes().send(5, 'position')
    await tick(EVERY * 10)
    expect(thing.properties.position!.value).toBe(5)
    expect(reads('position')).toBe(1)
    // Kept by an open stream, it never goes stale.
    expect(thing.properties.position!.stale).toBe(false)
    leave()
  })

  it('shares its Thing’s one stream with the other observed properties', async () => {
    const { thing, streams, reads, changes } = live()
    thing.follow('position')
    await tick()
    thing.follow('speed')
    await tick()
    // Followed once the stream is open, it is read at once: the stream tells only changes.
    expect(reads('speed')).toBe(1)
    changes().send(7, 'speed')
    await tick()
    expect(thing.properties.speed!.value).toBe(7)
    expect(streams.properties).toHaveLength(1)
  })

  it('is read again 250 ms after a burst of its values, as the last may have been dropped', async () => {
    const { thing, reads, changes, values } = live()
    thing.follow('position')
    await tick()
    for (const value of [10, 11, 12]) {
      changes().send(value, 'position')
      await tick(10)
    }
    values.position = 13
    expect(reads('position')).toBe(1)
    await tick(SETTLE - 10)
    expect(reads('position')).toBe(2)
    expect(thing.properties.position!.value).toBe(13)
    // A lone value is no burst.
    await tick(SETTLE * 4)
    changes().send(14, 'position')
    await tick(SETTLE * 4)
    expect(reads('position')).toBe(2)
  })

  it('goes stale 5 s after its stream broke, and is fresh once it opens and is read', async () => {
    const { server, thing, changes, streams } = live()
    thing.follow('position')
    await tick()
    server.routes.set('GET /api/v1/stage/properties', () => json({ detail: 'Bad Gateway' }, 502))
    changes().fail()
    await tick(STALE - 1)
    expect(thing.properties.position!.stale).toBe(false)
    await tick(1)
    expect(thing.properties.position!.stale).toBe(true)
    server.routes.set('GET /api/v1/stage/properties', (r: Received) => {
      const stream = server.eventStream(r)
      streams.properties!.push(stream)
      return stream.response
    })
    await tick(5_000)
    expect(thing.properties.position).toMatchObject({ stale: false, value: 1 })
  })

  it('is read once the connection is back, if its stream opened again while it was away', async () => {
    const { thing, reads, changes, streams } = live()
    thing.follow('position')
    await tick()
    expect(reads('position')).toBe(1)
    // The service restarts: the stream breaks, and the connection is away.
    thing.pause(true)
    changes().fail()
    // The stream is back before contact is: nothing is read while the connection is away.
    await tick(FIRST_RETRY)
    await tick()
    expect(streams.properties).toHaveLength(2)
    expect(reads('position')).toBe(1)
    // Contact: the stream told nothing as it opened, and nothing since, so it is read now.
    thing.pause(false)
    await tick()
    expect(reads('position')).toBe(2)
    expect(thing.properties.position).toMatchObject({ stale: false, value: 1 })
  })

  it('keeps a value the stream told over an older read’s answer', async () => {
    const { server, thing, changes } = live()
    thing.follow('speed')
    await tick()
    const slow = deferred<Response>()
    server.routes.set('GET /api/v1/stage/speed', () => slow.promise)
    void thing.read('speed')
    await tick()
    changes().send(9, 'speed')
    await tick()
    slow.resolve(json(2))
    await tick()
    expect(thing.properties.speed!.value).toBe(9)
  })
})

describe('a polled property', () => {
  it('is read at once, then at the quickest interval asked, until the last follower leaves', async () => {
    const { thing, reads } = live()
    const leaveSlow = thing.follow('step')
    const leaveQuick = thing.follow('step', 300)
    await tick()
    expect(reads('step')).toBe(2)
    await tick(900)
    expect(reads('step')).toBe(5)
    leaveQuick()
    await tick(EVERY)
    expect(reads('step')).toBe(6)
    leaveSlow()
    await tick(EVERY * 5)
    expect(reads('step')).toBe(6)
    // Unconfirmed since, it goes stale.
    expect(thing.properties.step!.stale).toBe(true)
  })

  it('is read again after its Thing’s events, at most every 250 ms', async () => {
    const { thing, reads, events } = live()
    thing.follow('step', 60_000)
    await tick()
    expect(reads('step')).toBe(1)
    events().send(1, 'moved')
    await tick()
    expect(reads('step')).toBe(2)
    events().send(2, 'moved')
    events().send(3, 'moved')
    await tick(AFTER_EVENT - 1)
    expect(reads('step')).toBe(2)
    await tick(1)
    expect(reads('step')).toBe(3)
  })

  it('is not polled while the connection is away, and is read at once when it is back', async () => {
    const { thing, reads } = live()
    thing.follow('step')
    await tick()
    thing.pause(true)
    await tick(EVERY * 5)
    expect(reads('step')).toBe(1)
    thing.pause(false)
    await tick()
    expect(reads('step')).toBe(2)
    await tick(EVERY)
    expect(reads('step')).toBe(3)
  })

  it('is read one at a time, and once more if asked meanwhile', async () => {
    const { server, thing, reads } = live()
    const slow = deferred<Response>()
    server.routes.set('GET /api/v1/stage/step', () => slow.promise)
    const reading = thing.read('step')
    void thing.read('step')
    void thing.read('step')
    await tick()
    expect(reads('step')).toBe(1)
    server.routes.set('GET /api/v1/stage/step', () => json(4))
    slow.resolve(json(3))
    await reading
    expect(reads('step')).toBe(2)
    expect(thing.properties.step!.value).toBe(4)
  })

  it('keeps its value when a read fails, and says why', async () => {
    const { server, thing } = live()
    thing.follow('step')
    await tick()
    server.routes.set('GET /api/v1/stage/step', () => json({ detail: 'hardware: no answer' }, 500))
    await tick(EVERY)
    expect(thing.properties.step).toMatchObject({ value: 3, unread: 'hardware: no answer' })
  })
})

describe('a write', () => {
  it('shows at once, and once taken, the property is read again', async () => {
    const { thing, reads, values } = live()
    thing.follow('step', 60_000)
    await tick()
    const writing = thing.write('step', 8)
    expect(thing.properties.step).toMatchObject({ value: 8, writing: true })
    // The device rounds what it is given.
    values.step = 10
    expect(await writing).toBe(true)
    await tick()
    expect(reads('step')).toBe(2)
    expect(thing.properties.step).toMatchObject({ value: 10, writing: false, refusal: undefined })
  })

  it('goes back, with the service’s reason, when it is refused', async () => {
    const { server, thing } = live()
    thing.follow('step')
    await tick()
    server.routes.set('PUT /api/v1/stage/step', () =>
      json({ detail: [{ loc: ['body'], msg: 'Value error, too far', type: 'value_error' }] }, 422),
    )
    expect(await thing.write('step', 99)).toBe(false)
    expect(thing.properties.step).toMatchObject({ value: 3, refusal: 'too far', writing: false })
  })

  it('is refused for a property without a form to write it', async () => {
    const { thing } = live()
    await expect(thing.write('position', 1)).rejects.toThrow('stage has no position to write')
    expect(() => thing.follow('secret')).toThrow('stage has no secret to read')
  })
})

describe('events', () => {
  it('are told to their listeners, on a stream open only while it is needed', async () => {
    const { thing, events, streams } = live()
    const told: unknown[] = []
    const leave = thing.onEvent('moved', (event) => told.push(event.data))
    await tick()
    events().send(4, 'moved')
    events().send(5, 'other')
    await tick()
    expect(told).toEqual([4])
    leave()
    await tick(LINGER)
    expect(streams.events![0]!.open).toBe(false)
  })
})

describe('a new description', () => {
  it('moves the streams to its forms, and reads again what is followed', async () => {
    const { server, client, thing, reads } = live()
    thing.follow('position')
    thing.follow('step')
    await tick()
    const before = { position: reads('position'), step: reads('step') }
    // The same description changes nothing.
    thing.describe(consume(client, 'stage', stage))
    await tick()
    expect(reads('position')).toBe(before.position)
    const grown = describeThing('stage', {
      properties: {
        position: { type: 'number', observable: true, readOnly: true },
        step: { type: 'integer' },
        zoom: { type: 'number' },
      },
    })
    thing.describe(consume(client, 'stage', grown))
    await tick(FIRST_RETRY)
    expect(reads('step')).toBe(before.step + 1)
    expect(reads('position')).toBe(before.position + 1)
    expect(thing.properties.zoom).toMatchObject({ known: false })
    // Its stream is at the same address: the open one, lingering, is joined again.
    expect(server.requests('GET /api/v1/stage/properties').length).toBe(1)
  })
})

describe('dispose', () => {
  it('stops every stream and every poll', async () => {
    const { thing, reads, streams } = live()
    thing.follow('position')
    thing.follow('step')
    await tick()
    thing.dispose()
    await tick(LINGER + EVERY * 5)
    expect(reads('step')).toBe(1)
    expect(streams.properties![0]!.open).toBe(false)
  })
})
