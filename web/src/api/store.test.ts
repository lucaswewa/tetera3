// @vitest-environment node
// The client in the app (ADR-0022): the connection's store, the Things' store and the
// composables, in an app with the fake service's client provided.
import { createPinia, setActivePinia } from 'pinia'
import { afterEach, beforeEach, describe, expect, expectTypeOf, it, vi } from 'vitest'
import { createApp, effectScope, type App } from 'vue'
import { Client } from './client'
import { HEARTBEAT, LOST_AFTER } from './connection'
import { EVERY } from './live'
import {
  provideClient,
  useClient,
  useConnectionStore,
  useEvents,
  useProperty,
  useThing,
  useThingsStore,
} from './store'
import {
  ROOT,
  describeThing,
  fakeServer,
  json,
  type FakeEventStream,
  type Received,
} from './testing'
import type { TypedThing } from './typed'
import type { Fixture } from './typed.fixture'

beforeEach(() => {
  vi.useFakeTimers({
    toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval', 'performance', 'Date'],
  })
})
const stops: (() => void)[] = []
afterEach(() => {
  for (const stop of stops.splice(0)) stop()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

const tick = (ms = 0) => vi.advanceTimersByTimeAsync(ms)

const stage = describeThing('stage', {
  properties: { step: { type: 'integer' } },
  events: { moved: { data: { type: 'number' } } },
})

/** An app with Pinia, and the fake service's client provided. */
function inApp(descriptions: Record<string, unknown> = { stage }) {
  const values: Record<string, unknown> = { step: 3 }
  const events: FakeEventStream[] = []
  const server = fakeServer({
    'GET /api/v1/things/': () =>
      json(Object.fromEntries(Object.keys(descriptions).map((name) => [name, `${ROOT}${name}/`]))),
    'GET /api/v1/thing_descriptions/': () => json(descriptions),
    'GET /api/v1/stage/step': () => json(values.step),
    'PUT /api/v1/stage/step': (r: Received) => {
      values.step = JSON.parse(r.body!)
      return new Response(null, { status: 201 })
    },
    'GET /api/v1/stage/events': (r: Received) => {
      const stream = server.eventStream(r)
      events.push(stream)
      return stream.response
    },
  })
  const client = new Client({ root: ROOT, fetch: server.fetch })
  const app: App = createApp({})
  const pinia = createPinia()
  app.use(pinia)
  provideClient(app, client)
  setActivePinia(pinia)
  stops.push(() => useConnectionStore().connection.stop())
  const reads = () => server.requests('GET /api/v1/stage/step').length
  return { server, client, app, values, events, reads, descriptions }
}

/** Runs `use` in a scope of its own, as a component would, and returns what it gave, and the scope. */
function scoped<T>(use: () => T): [T, () => void] {
  const scope = effectScope()
  const given = scope.run(use)!
  stops.push(() => scope.stop())
  return [given, () => scope.stop()]
}

describe('the connection’s store', () => {
  it('starts the connection with the app’s client, and shows its state', async () => {
    const { server, client } = inApp()
    const connection = useConnectionStore()
    expect(connection.client).toBe(client)
    expect([connection.state, connection.shown]).toEqual(['connecting', 'connected'])
    await tick()
    expect([connection.state, connection.shown]).toEqual(['connected', 'connected'])
    expect(Object.keys(connection.descriptions ?? {})).toEqual(['stage'])
    server.kill()
    await tick(HEARTBEAT)
    expect([connection.state, connection.shown]).toEqual(['reconnecting', 'reconnecting'])
    expect(connection.error?.kind).toBe('network')
    await tick(LOST_AFTER)
    expect(connection.shown).toBe('lost')
    server.revive()
    connection.retry()
    await tick()
    expect(connection.shown).toBe('connected')
  })

  it('is one connection for the whole app', async () => {
    const { server } = inApp()
    useConnectionStore()
    useConnectionStore()
    useThingsStore()
    await tick()
    expect(server.requests('GET /api/v1/thing_descriptions/')).toHaveLength(1)
  })
})

describe('the client', () => {
  it('is the one the app provides, or else one for the page', () => {
    const { app, client } = inApp()
    expect(app.runWithContext(() => useClient())).toBe(client)
    vi.stubGlobal('location', { href: 'http://tetera.test/page' })
    const page = useClient()
    expect(page.url('things/').href).toBe('http://tetera.test/api/v1/things/')
    expect(useClient()).toBe(page)
  })
})

describe('the Things’ store', () => {
  it('gives a Thing once its description is read, the same each time, and none it lacks', async () => {
    inApp()
    const things = useThingsStore()
    expect(things.thing('stage')).toBeUndefined()
    await tick()
    const found = things.thing('stage')
    expect(found?.description.title).toBe('stage')
    expect(things.thing('stage')).toBe(found)
    expect(things.thing('camera')).toBeUndefined()
  })

  it('gives its Things the new descriptions the connection reads', async () => {
    const { server, descriptions } = inApp()
    const things = useThingsStore()
    await tick()
    const found = things.thing('stage')!
    server.kill()
    await tick(HEARTBEAT)
    descriptions.stage = describeThing('stage', {
      properties: { step: { type: 'integer' }, zoom: { type: 'number' } },
    })
    server.revive()
    await tick(1_000)
    expect(useConnectionStore().state).toBe('connected')
    expect(Object.keys(found.description.properties ?? {})).toEqual(['step', 'zoom'])
  })
})

describe('useProperty', () => {
  it('keeps a property up while its scope lasts, from the moment its Thing is known', async () => {
    const { reads } = inApp()
    const [step, leave] = scoped(() => useProperty('stage', 'step'))
    expect(step.state.value).toBeUndefined()
    await tick()
    expect(step.state.value).toMatchObject({ known: true, value: 3 })
    await tick(EVERY * 2)
    expect(reads()).toBe(3)
    leave()
    await tick(EVERY * 5)
    expect(reads()).toBe(3)
  })

  it('polls nothing while the connection is away, and reads at once when it is back', async () => {
    const { server, reads } = inApp()
    scoped(() => useProperty('stage', 'step'))
    await tick()
    server.kill()
    await tick(HEARTBEAT)
    expect(useConnectionStore().state).toBe('reconnecting')
    const away = reads()
    // Contact is tried meanwhile; the property is not.
    await tick(EVERY * 10)
    expect(reads()).toBe(away)
    server.revive()
    useConnectionStore().retry()
    await tick()
    expect(reads()).toBe(away + 1)
  })

  it('writes through its Thing, once the Thing is known', async () => {
    const { server } = inApp()
    const [step] = scoped(() => useProperty('stage', 'step'))
    await expect(step.write(5)).rejects.toThrow('there is no Thing stage to write to')
    await tick()
    expect(await step.write(5)).toBe(true)
    expect(server.requests('PUT /api/v1/stage/step').map((r) => r.body)).toEqual(['5'])
    await tick()
    expect(step.state.value?.value).toBe(5)
  })
})

describe('useEvents', () => {
  it('keeps the newest few of an event while its scope lasts', async () => {
    const { events } = inApp()
    const [moved, leave] = scoped(() => useEvents('stage', 'moved', 2))
    await tick()
    for (const n of [1, 2, 3]) events[0]!.send(n, 'moved')
    await tick()
    expect(moved.value.map((event) => event.data)).toEqual([2, 3])
    leave()
    events[0]!.send(4, 'moved')
    await tick()
    expect(moved.value.map((event) => event.data)).toEqual([2, 3])
  })
})

describe('useThing', () => {
  it('gives a typed facade while the Thing’s description is known', async () => {
    const { server } = inApp({
      stage: describeThing('stage', {
        properties: { position: { type: 'object', readOnly: true } },
      }),
      camera: describeThing('camera', {}),
    })
    server.routes.set('GET /api/v1/stage/position', { x: 1, y: 2 })
    const [typed] = scoped(() => useThing<'stage', Fixture>('stage'))
    expectTypeOf(typed.value).toEqualTypeOf<TypedThing<'stage', Fixture> | undefined>()
    expect(typed.value).toBeUndefined()
    await tick()
    expect(await typed.value?.read('position')).toEqual({ x: 1, y: 2 })
  })
})
