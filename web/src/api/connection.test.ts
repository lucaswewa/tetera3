// @vitest-environment node
// The connection (ADR-0022): contact, the heartbeat, a break, the loss after 5 s, and contact
// made again, the streams opened at once.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { watch } from 'vue'
import { Client } from './client'
import {
  Connection,
  FIRST_CONTACT_RETRY,
  HEARTBEAT,
  HEARTBEAT_LIMIT,
  LOST_AFTER,
  shownState,
  type ConnectionState,
} from './connection'
import { ROOT, describeThing, fakeServer, json, never, timeUntil, type FakeServer } from './testing'

beforeEach(() => {
  vi.useFakeTimers({
    toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval', 'performance', 'Date'],
  })
})
afterEach(() => {
  vi.useRealTimers()
})

const tick = (ms = 0) => vi.advanceTimersByTimeAsync(ms)

const stage = describeThing('stage', { properties: { step: { type: 'integer' } } })
const camera = describeThing('camera', { streams: ['preview'] })

/** A service with `things`, and a connection to it, whose states are recorded with their times. */
function service(things: Record<string, unknown> = { stage }) {
  const server = fakeServer()
  const serve = (all: Record<string, unknown>) => {
    server.routes.set('GET /api/v1/thing_descriptions/', all)
    server.routes.set(
      'GET /api/v1/things/',
      Object.fromEntries(Object.keys(all).map((name) => [name, `${ROOT}${name}/`])),
    )
  }
  serve(things)
  const client = new Client({ root: ROOT, fetch: server.fetch })
  const connection = new Connection(client)
  const states: [number, ConnectionState][] = []
  const started = performance.now()
  watch(connection.state, (state) => states.push([performance.now() - started, state]), {
    flush: 'sync',
  })
  return { server, client, connection, states, serve }
}

const count = (server: FakeServer, key: string) => server.requests(key).length

describe('the connection', () => {
  it('makes contact by reading the descriptions, then beats every 2 s', async () => {
    const { server, connection } = service()
    connection.start()
    connection.start() // started once
    expect(connection.state.value).toBe('connecting')
    await tick()
    expect(connection.state.value).toBe('connected')
    expect(connection.descriptions.value).toEqual({ stage })
    expect(count(server, 'GET /api/v1/thing_descriptions/')).toBe(1)
    await tick(HEARTBEAT * 3)
    expect(count(server, 'GET /api/v1/things/')).toBe(3)
    expect(count(server, 'GET /api/v1/thing_descriptions/')).toBe(1)
    connection.stop()
  })

  it('breaks, reconnects, is lost 5 s after the last contact, and comes back', async () => {
    const { server, connection, states } = service()
    connection.start()
    await tick()
    await tick(HEARTBEAT) // a beat, at 2 s: the last contact
    server.kill()
    await tick(HEARTBEAT) // the next beat, at 4 s, has no answer
    expect(connection.state.value).toBe('reconnecting')
    expect(connection.error.value?.kind).toBe('network')
    await tick(LOST_AFTER)
    expect(connection.state.value).toBe('lost')
    // The descriptions are kept while it is away.
    expect(connection.descriptions.value).toEqual({ stage })
    server.revive()
    await tick(4_000)
    expect(connection.state.value).toBe('connected')
    expect(connection.error.value).toBeUndefined()
    expect(states).toEqual([
      [0, 'connected'],
      [4_000, 'reconnecting'],
      [2_000 + LOST_AFTER, 'lost'],
      [expect.any(Number), 'connected'],
    ])
    connection.stop()
  })

  it('tries contact at once after a break, then after 250 ms, doubling to 4 s', async () => {
    const { server, connection } = service()
    connection.start()
    await tick()
    server.kill()
    await tick(HEARTBEAT)
    const waits: number[] = []
    for (let i = 0; i < 7; i++) {
      const before = server.received.length
      waits.push(await timeUntil(() => server.received.length > before))
    }
    expect(waits).toEqual([FIRST_CONTACT_RETRY, 500, 1000, 2000, 4000, 4000, 4000])
    connection.stop()
  })

  it('takes a heartbeat with no answer within its limit for a break', async () => {
    const { server, connection, states } = service()
    connection.start()
    await tick()
    server.routes.set('GET /api/v1/things/', () => never())
    await tick(HEARTBEAT + HEARTBEAT_LIMIT - 1)
    expect(states).toEqual([[0, 'connected']])
    await tick(1)
    // Broken at the limit; and contact made again at once, as the descriptions still answer.
    expect(states).toEqual([
      [0, 'connected'],
      [HEARTBEAT + HEARTBEAT_LIMIT, 'reconnecting'],
      [HEARTBEAT + HEARTBEAT_LIMIT, 'connected'],
    ])
    connection.stop()
  })

  it('is lost 5 s after it starts when the service never answers', async () => {
    const { server, connection, states } = service()
    server.kill()
    connection.start()
    await tick(LOST_AFTER - 1)
    expect(connection.state.value).toBe('connecting')
    await tick(1)
    expect(connection.state.value).toBe('lost')
    server.revive()
    connection.retry()
    await tick()
    expect(states.map(([, state]) => state)).toEqual(['lost', 'connected'])
    connection.stop()
  })

  it('opens the streams at once once contact is made again', async () => {
    const { server, client, connection } = service()
    let streams = 0
    server.routes.set('GET /api/v1/stage/properties', (request) => {
      streams += 1
      return server.eventStream(request).response
    })
    connection.start()
    client.events(new URL('stage/properties', ROOT), () => undefined)
    await tick()
    server.kill()
    // The stream breaks, and is tried after 250 ms, 500, 1 s, 2 s and 4 s: its next try is at
    // 7.75 s, long after the loss at 5 s.
    await tick(LOST_AFTER)
    expect(connection.state.value).toBe('lost')
    const tried = streams
    server.revive()
    connection.retry()
    await tick()
    expect(connection.state.value).toBe('connected')
    expect(streams).toBe(tried + 1)
    connection.stop()
  })

  it('reads the descriptions again when the list’s names change', async () => {
    const { server, connection, serve } = service()
    connection.start()
    await tick()
    serve({ stage, camera })
    await tick(HEARTBEAT)
    expect(connection.descriptions.value).toEqual({ stage, camera })
    expect(count(server, 'GET /api/v1/thing_descriptions/')).toBe(2)
    expect(connection.state.value).toBe('connected')
    connection.stop()
  })

  it('reads the descriptions again at each contact, as a restarted service may serve others', async () => {
    const { server, connection, serve } = service()
    connection.start()
    await tick()
    server.kill()
    await tick(HEARTBEAT)
    serve({ camera })
    server.revive()
    await tick(FIRST_CONTACT_RETRY)
    expect(connection.descriptions.value).toEqual({ camera })
    connection.stop()
  })

  it('checks at once when a call has no answer', async () => {
    const { server, client, connection } = service()
    connection.start()
    await tick()
    server.kill()
    await client.request(new URL('stage/step', ROOT)).catch(() => undefined)
    await tick()
    expect(connection.state.value).toBe('reconnecting')
    expect(count(server, 'GET /api/v1/things/')).toBe(1)
    connection.stop()
  })

  it('keeps to its own waits while away, however many calls fail meanwhile', async () => {
    const { server, client, connection } = service()
    connection.start()
    await tick()
    server.kill()
    await tick(HEARTBEAT)
    expect(connection.state.value).toBe('reconnecting')
    const contacts = () => count(server, 'GET /api/v1/thing_descriptions/')
    const before = contacts()
    for (let i = 0; i < 5; i++) {
      await client.request(new URL('stage/step', ROOT)).catch(() => undefined)
    }
    await tick(FIRST_CONTACT_RETRY - 1)
    expect(contacts()).toBe(before)
    await tick(1)
    expect(contacts()).toBe(before + 1)
    connection.stop()
  })

  it('stops following: no request after, and its state as it was', async () => {
    const { server, connection } = service()
    connection.start()
    await tick()
    connection.stop()
    const requests = server.received.length
    await tick(60_000)
    expect(server.received.length).toBe(requests)
    expect(connection.state.value).toBe('connected')
  })

  it('takes a 5xx from the descriptions for a failed contact', async () => {
    const { server, connection } = service()
    server.routes.set('GET /api/v1/thing_descriptions/', () => json({ detail: 'Bad Gateway' }, 502))
    connection.start()
    await tick(LOST_AFTER)
    expect(connection.state.value).toBe('lost')
    expect(connection.error.value).toMatchObject({ kind: 'server', status: 502 })
    connection.stop()
  })
})

describe('shownState', () => {
  it('shows nothing yet before the first contact, and each other state as it is', () => {
    expect(shownState('connecting')).toBe('connected')
    expect(shownState('connected')).toBe('connected')
    expect(shownState('reconnecting')).toBe('reconnecting')
    expect(shownState('lost')).toBe('lost')
  })
})
