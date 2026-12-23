// What the shell adds to the app (P1.11): P1.10's client, provided for the whole app, and its
// connection, started, whose state the banner shows as P1.10's store gives it for the shell
// (ADR-0022). Against P1.10's fake service, on fake timers, as its store's tests are.
import { createPinia } from 'pinia'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createApp, inject } from 'vue'
import {
  CLIENT,
  Client,
  HEARTBEAT,
  LONGEST_CONTACT_RETRY,
  LOST_AFTER,
  useConnectionStore,
} from '../api'
import { ROOT, fakeServer, json } from '../api/testing'
import { useConnection } from './connection'
import { install } from './index'

beforeEach(() => {
  vi.useFakeTimers({
    toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval', 'performance', 'Date'],
  })
})
const stops: (() => void)[] = []
afterEach(() => {
  for (const stop of stops.splice(0)) stop()
  vi.useRealTimers()
})

const tick = (ms = 0) => vi.advanceTimersByTimeAsync(ms)

/** An app the shell has been installed in, with the fake service's client. */
function installed() {
  const server = fakeServer({
    'GET /api/v1/things/': () => json({}),
    'GET /api/v1/thing_descriptions/': () => json({}),
  })
  const client = new Client({ root: ROOT, fetch: server.fetch })
  const app = createApp({ render: () => null })
  app.use(createPinia())
  install(app, client)
  stops.push(() => app.runWithContext(() => useConnectionStore()).connection.stop())
  return { server, client, app, shown: app.runWithContext(() => useConnection()) }
}

describe('install', () => {
  it('provides the client for the whole app, and starts its connection', async () => {
    const { server, client, app } = installed()
    expect(app.runWithContext(() => inject(CLIENT))).toBe(client)
    await tick()
    expect(server.requests('GET /api/v1/thing_descriptions/')).toHaveLength(1)
  })

  it('gives the banner the connection’s state, as P1.10’s store shows it', async () => {
    const { server, shown } = installed()
    // Connecting, the page shows nothing yet.
    expect(shown.value).toBe('connected')
    await tick()
    expect(shown.value).toBe('connected')
    server.kill()
    await tick(HEARTBEAT)
    expect(shown.value).toBe('reconnecting')
    await tick(LOST_AFTER)
    expect(shown.value).toBe('lost')
    server.revive()
    await tick(LONGEST_CONTACT_RETRY)
    expect(shown.value).toBe('connected')
  })
})
