// @vitest-environment node
// A Thing's own socket (P3.15, ADR-0022), against the fake service's: the changes and events a
// page follows, over one socket a Thing, which every follower shares and which lingers 1 s after
// the last has left; asked for as followers come, and again at each opening; opened again after
// each break, 250 ms doubling to 5 s, and at once when the client is woken, each break told; the
// token its first message; and the streams of events where a description gives no socket.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { Client, FIRST_RETRY, LINGER, LONGEST_RETRY, STEADY, type ClientOptions } from './client'
import type { ApiError } from './errors'
import { LiveThing } from './live'
import {
  ROOT,
  describeThing,
  fakeServer,
  json,
  memoryStorage,
  timeUntil,
  type FakeThing,
  type FakeThingSocket,
  type Received,
  type Route,
} from './testing'
import { consume } from './thing'
import { TOKEN_KEY, Token } from './token'

beforeEach(() => {
  vi.useFakeTimers({
    toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval', 'performance', 'Date'],
  })
})
afterEach(() => {
  vi.useRealTimers()
})

/** Lets the time go by, `ms` of it, and what it starts run. */
const tick = (ms = 0) => vi.advanceTimersByTimeAsync(ms)

/** The stage, as a Thing's code declares it: two observable properties, and an event. */
const STAGE: FakeThing = {
  properties: {
    position: { type: 'object', observable: true, readOnly: true },
    moving: { type: 'boolean', observable: true, readOnly: true },
    step: { type: 'number' },
  },
  actions: { move: { input: { type: 'object' } } },
  events: { arrived: { data: { type: 'object' } } },
}

/** Its socket, as the fake service's description gives it. */
const SOCKET = 'ws://tetera.test/api/v1/stage/ws'

/** What the socket asks for, as teta-wot's messages say it. */
const ASKED = [
  'addPropertyObservation moving',
  'addPropertyObservation position',
  'addEventSubscription arrived',
]

/** The fake service, its client, and its stage, described with its socket unless told. */
function connect(routes: Record<string, Route> = {}, options: ClientOptions = {}, socket = true) {
  const server = fakeServer(routes)
  const client = new Client({
    root: ROOT,
    fetch: server.fetch,
    openSocket: server.openSocket,
    ...options,
  })
  const thing = consume(client, 'stage', describeThing('stage', STAGE, { socket }))
  return { server, client, thing }
}

/** What `socket` was asked, but the token: each message's type and the names it gives. */
function asked(socket: FakeThingSocket | undefined): string[] {
  return (socket?.messages ?? [])
    .filter((message) => message.authorization === undefined)
    .map((message) => {
      const names = typeof message.data === 'object' && message.data !== null ? message.data : {}
      return `${String(message.messageType)} ${Object.keys(names).join(',')}`
    })
}

describe('a Thing’s socket', () => {
  it('tells its changes and its events over one socket, and holds no stream', async () => {
    const { server, client, thing } = connect()
    const changes: [string, unknown][] = []
    const events: [string, unknown][] = []
    let opened = 0
    thing.observeProperties((name, value) => changes.push([name, value]), {
      onOpen: () => (opened += 1),
    })
    thing.subscribeEvents((name, data) => events.push([name, data]))
    await tick()
    expect(server.sockets.map((socket) => socket.url)).toEqual([SOCKET])
    const socket = server.sockets[0]
    expect(asked(socket)).toEqual(ASKED)
    expect(opened).toBe(1)

    server.change('stage', 'position', { x: 1, y: 2, z: 3 })
    server.change('stage', 'moving', true)
    server.emit('stage', 'arrived', { x: 1, y: 2, z: 3 })
    // What none of its followers asked for is let go, as is what can't be read.
    socket?.message(JSON.stringify({ messageType: 'propertyStatus', data: { step: 3 } }))
    socket?.message('not JSON')
    socket?.message(JSON.stringify([1, 2]))
    socket?.message(new ArrayBuffer(4))
    expect(changes).toEqual([
      ['position', { x: 1, y: 2, z: 3 }],
      ['moving', true],
    ])
    expect(events).toEqual([['arrived', { x: 1, y: 2, z: 3 }]])
    expect([client.openSockets, client.openStreams, server.received.length]).toEqual([1, 0, 0])
  })

  it('tells each follower what it follows alone, and asks for each name once an opening', async () => {
    const { server, thing } = connect()
    const positions: unknown[] = []
    const moving: unknown[] = []
    const arrivals: unknown[] = []
    thing.observeProperty('position', (value) => positions.push(value))
    await tick()
    // Joined once the socket is open: told at once, and what it follows asked for now.
    let opened = 0
    thing.observeProperty('moving', (value) => moving.push(value), { onOpen: () => (opened += 1) })
    thing.observeProperty('position', (value) => positions.push(value))
    thing.subscribeEvent('arrived', (data) => arrivals.push(data))
    expect(opened).toBe(1)
    expect(asked(server.sockets[0])).toEqual([
      'addPropertyObservation position',
      'addPropertyObservation moving',
      'addEventSubscription arrived',
    ])
    server.change('stage', 'position', 1)
    server.change('stage', 'moving', false)
    server.emit('stage', 'arrived', { x: 0 })
    expect([positions, moving, arrivals]).toEqual([[1, 1], [false], [{ x: 0 }]])
    expect(server.sockets).toHaveLength(1)
  })

  it('says what it observes: what the socket tells, or the streams where it gives none', () => {
    const { client, thing } = connect()
    expect(['position', 'moving', 'step'].map((name) => thing.observes(name))).toEqual([
      true,
      true,
      false,
    ])
    expect(thing.tellsEvents).toBe(true)
    const streams = consume(client, 'stage', describeThing('stage', STAGE))
    expect(['position', 'moving', 'step'].map((name) => streams.observes(name))).toEqual([
      true,
      true,
      false,
    ])
    expect(streams.tellsEvents).toBe(true)
    const quiet = consume(
      client,
      'light',
      describeThing('light', { properties: {} }, { socket: true }),
    )
    expect([quiet.observes('on'), quiet.tellsEvents]).toEqual([false, false])
  })

  it('is kept for a follower who comes back within the linger, and closed after it', async () => {
    const { server, client, thing } = connect()
    const leave = thing.observeProperty('position', () => undefined)
    const leaveEvent = thing.subscribeEvent('arrived', () => undefined)
    await tick()
    leave()
    leaveEvent()
    leave()
    await tick(LINGER - 1)
    expect(server.sockets[0]?.closed).toBeUndefined()
    let opened = 0
    const back = thing.observeProperties(() => undefined, { onOpen: () => (opened += 1) })
    expect(opened).toBe(1)
    await tick(LINGER * 2)
    expect([server.sockets.length, server.sockets[0]?.closed]).toEqual([1, undefined])

    back()
    await tick(LINGER)
    expect(server.sockets[0]?.closed).toEqual({ code: 1000, reason: 'no one follows the Thing' })
    expect(client.openSockets).toBe(0)
    // Followed again after it closed: another socket, which asks again.
    thing.observeProperty('position', () => undefined)
    await tick()
    expect(server.sockets).toHaveLength(2)
    expect(asked(server.sockets[1])).toEqual(['addPropertyObservation position'])
  })

  it('opens again after a break, 250 ms doubling to 5 s, telling each break, and asks again', async () => {
    const { server, client, thing } = connect()
    const troubles: string[] = []
    client.onTrouble((error) => troubles.push(error.kind))
    const errors: string[] = []
    let opened = 0
    thing.observeProperties(() => undefined, {
      onOpen: () => (opened += 1),
      onError: (error) => errors.push(error.kind),
    })
    thing.subscribeEvents(() => undefined)
    await tick()
    server.kill()
    const times: number[] = []
    for (let i = 0; i < 6; i += 1) {
      const count = server.sockets.length
      times.push(await timeUntil(() => server.sockets.length > count))
    }
    expect(times).toEqual([250, 500, 1000, 2000, 4000, LONGEST_RETRY])
    await tick()
    // The break, and each socket that couldn't be opened after it.
    expect(errors).toEqual(Array<string>(7).fill('network'))
    expect(troubles).toEqual(Array<string>(7).fill('network'))
    expect([opened, client.openSockets]).toEqual([1, 0])

    server.revive()
    await timeUntil(() => server.openSockets().length === 1, LONGEST_RETRY)
    expect([opened, client.openSockets]).toEqual([2, 1])
    const socket = server.openSockets()[0]
    expect(asked(socket)).toEqual(ASKED)
    const changes: unknown[] = []
    thing.observeProperty('position', (value) => changes.push(value))
    server.change('stage', 'position', 7)
    expect(changes).toEqual([7])
  })

  it('waits the first wait again once a socket stayed open 5 s', async () => {
    const { server, thing } = connect()
    thing.observeProperties(() => undefined)
    await tick()
    server.sockets[0]?.drop()
    await tick(FIRST_RETRY)
    expect(server.openSockets()).toHaveLength(1)
    server.sockets[1]?.drop()
    expect(await timeUntil(() => server.sockets.length === 3)).toBe(2 * FIRST_RETRY)
    await tick(STEADY)
    server.sockets[2]?.drop()
    expect(await timeUntil(() => server.sockets.length === 4)).toBe(FIRST_RETRY)
  })

  it('opens again at once, its wait cut short, when the client is woken', async () => {
    const { server, client, thing } = connect()
    let opened = 0
    thing.observeProperties(() => undefined, { onOpen: () => (opened += 1) })
    await tick()
    server.kill()
    await tick(FIRST_RETRY + 2 * FIRST_RETRY + 4 * FIRST_RETRY)
    const count = server.sockets.length
    expect(client.waiting).toBe(1)
    server.revive()
    client.wake()
    await tick()
    expect([server.sockets.length, server.openSockets().length, opened]).toEqual([count + 1, 1, 2])
  })

  it('lets go a name refused, and ends a follower left with nothing to follow', async () => {
    const { server, client, thing } = connect()
    const ended: ApiError[] = []
    const positions: unknown[] = []
    const changes: string[] = []
    thing.observeProperty('position', (value) => positions.push(value), {
      onEnd: (error) => ended.push(error),
    })
    thing.observeProperties((name) => changes.push(name))
    await tick()
    server.sockets[0]?.refuse('property', 'position', 403)
    expect(ended.map((error) => [error.kind, error.status, error.message])).toEqual([
      ['refused', 403, "Property 'position' is not observable."],
    ])
    server.change('stage', 'moving', true)
    socketSays(server.sockets[0], { position: 4 })
    expect([positions, changes]).toEqual([[], ['moving']])

    // Not asked again as it opens again, and once nothing is followed, closed after the linger.
    server.sockets[0]?.drop()
    await tick(FIRST_RETRY)
    expect(asked(server.openSockets()[0])).toEqual(['addPropertyObservation moving'])
    server.openSockets()[0]?.refuse('property', 'moving')
    expect(client.openSockets).toBe(1)
    await tick(LINGER)
    expect(client.openSockets).toBe(0)
    expect(server.sockets[1]?.closed?.code).toBe(1000)
  })

  it('follows the streams of events where the description gives no socket', async () => {
    const stream = (r: Received) => server.eventStream(r).response
    const { server, client, thing } = connect(
      { 'GET /api/v1/stage/properties': stream, 'GET /api/v1/stage/events': stream },
      {},
      false,
    )
    thing.observeProperties(() => undefined)
    thing.subscribeEvents(() => undefined)
    await tick()
    expect(server.sockets).toEqual([])
    expect(server.received.map((r) => r.url.pathname)).toEqual([
      '/api/v1/stage/properties',
      '/api/v1/stage/events',
    ])
    expect([client.openStreams, client.openSockets]).toEqual([2, 0])
  })
})

/** The service tells `socket` that each of `values` changed, whether or not it asked for them. */
function socketSays(socket: FakeThingSocket | undefined, values: Record<string, unknown>) {
  socket?.message(JSON.stringify({ messageType: 'propertyStatus', data: values }))
}

describe('the token over a Thing’s socket', () => {
  /** The token a test's service asks for. */
  const SECRET = 's3cret'
  const asking = { stage: describeThing('stage', STAGE, { socket: true, security: 'token' }) }

  /** A service on the lab's network, which asks for `SECRET`, and its client, which keeps `kept`. */
  function guarded(kept?: string) {
    const storage = memoryStorage(kept === undefined ? {} : { [TOKEN_KEY]: kept })
    const token = new Token({ storage, events: null })
    token.describe(asking)
    const connected = connect({}, { token })
    connected.server.token = SECRET
    return { ...connected, token }
  }

  const given = JSON.stringify({ authorization: `Bearer ${SECRET}` })

  it('is the first message, before what is followed is asked for', async () => {
    const { server, thing } = guarded(SECRET)
    thing.observeProperties(() => undefined)
    thing.subscribeEvents(() => undefined)
    await tick()
    const socket = server.sockets[0]
    expect(socket?.sent[0]).toBe(given)
    expect([socket?.authenticated, asked(socket)]).toEqual([true, ASKED])
  })

  it('isn’t sent on loopback, where the service asks for none', async () => {
    const { server, thing } = connect({}, { token: new Token({ storage: null, events: null }) })
    thing.observeProperties(() => undefined)
    await tick()
    expect(server.sockets[0]?.messages.map((m) => m.messageType)).toEqual([
      'addPropertyObservation',
      'addPropertyObservation',
    ])
  })

  it('is waited for before a socket opens, while none is kept', async () => {
    const { server, token, thing } = guarded()
    thing.observeProperties(() => undefined)
    await tick(60_000)
    expect([server.sockets.length, token.asked.value]).toEqual([0, 'missing'])
    token.give(SECRET)
    await tick()
    expect(server.sockets[0]?.sent[0]).toBe(given)
  })

  it('opens a socket refused it again once it is given, and not before', async () => {
    const { server, token, thing } = guarded('wrong')
    const errors: string[] = []
    thing.observeProperties(() => undefined, { onError: (error) => errors.push(error.kind) })
    await tick(60_000)
    expect(server.sockets.map((socket) => socket.readyState)).toEqual([3])
    expect([errors, token.asked.value, token.kept.value]).toEqual([
      ['unauthenticated'],
      'refused',
      false,
    ])
    token.give(SECRET)
    await tick()
    expect(server.sockets).toHaveLength(2)
    expect([server.sockets[1]?.sent[0], server.sockets[1]?.authenticated]).toEqual([given, true])
  })

  it('closes a socket that gave it as the browser signs out, to open with the next', async () => {
    const { server, token, thing } = guarded(SECRET)
    const errors: string[] = []
    thing.observeProperties(() => undefined, { onError: (error) => errors.push(error.kind) })
    await tick()
    token.forget()
    expect(server.sockets[0]?.closed).toEqual({ code: 1000, reason: 'the browser signed out' })
    await tick(60_000)
    expect([errors, server.sockets.length, token.asked.value]).toEqual([
      ['unauthenticated'],
      1,
      'signed-out',
    ])
    token.give(SECRET)
    await tick()
    expect([server.sockets.length, server.sockets[1]?.sent[0]]).toEqual([2, given])
  })
})

describe('a live Thing over its socket', () => {
  it('keeps what it observes by the socket, read as it opens, again after a restart', async () => {
    let at = { x: 0, y: 0, z: 0 }
    const { server, client, thing } = connect({
      'GET /api/v1/stage/position': () => json(at),
      'GET /api/v1/stage/step': 100,
    })
    const live = new LiveThing(thing)
    const arrivals: unknown[] = []
    live.follow('position')
    live.onEvent('arrived', (event) => arrivals.push(event.data))
    await tick()
    expect(live.properties.position?.value).toEqual({ x: 0, y: 0, z: 0 })
    server.change('stage', 'position', { x: 5, y: 0, z: 0 })
    server.emit('stage', 'arrived', { x: 5, y: 0, z: 0 })
    expect(live.properties.position?.value).toEqual({ x: 5, y: 0, z: 0 })
    expect(arrivals).toEqual([{ x: 5, y: 0, z: 0 }])
    expect([server.sockets.length, client.openStreams]).toEqual([1, 0])

    // The service restarts, and the stage moved meanwhile: read again as the socket opens.
    server.kill()
    at = { x: 9, y: 9, z: 9 }
    await tick(FIRST_RETRY)
    server.revive()
    client.wake()
    await tick()
    expect(live.properties.position?.value).toEqual({ x: 9, y: 9, z: 9 })
    server.emit('stage', 'arrived', { x: 9, y: 9, z: 9 })
    expect(arrivals).toHaveLength(2)
    expect(server.openSockets()).toHaveLength(1)
    live.dispose()
  })

  it('polls what the socket doesn’t tell, and reads it again after each event', async () => {
    let step = 100
    const { server, thing } = connect({
      'GET /api/v1/stage/step': () => json(step),
    })
    const live = new LiveThing(thing)
    live.follow('step')
    await tick()
    expect(live.properties.step?.value).toBe(100)
    expect(asked(server.sockets[0])).toEqual(['addEventSubscription arrived'])
    step = 50
    server.emit('stage', 'arrived', null)
    await tick()
    expect(live.properties.step?.value).toBe(50)
    live.dispose()
  })
})
