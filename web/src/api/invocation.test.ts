// @vitest-environment node
// Actions' invocations (ADR-0022): started, followed by polling with its waits growing, ended
// each way, cancelled, and given up.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { Client } from './client'
import type { ApiError } from './errors'
import { FIRST_POLL, LONGEST_POLL } from './invocation'
import type { InvocationRecord, InvocationStatus } from './invocation'
import {
  ROOT,
  describeThing,
  fakeServer,
  invocationRecord,
  json,
  never,
  problem,
  timeUntil,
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
  actions: { move: { input: { type: 'object' } }, home: {} },
})

const ID = '3f2c5a1e-8b7d-4c6a-9e0f-1a2b3c4d5e6f'
const AT = `/api/v1/action_invocations/${ID}`

/**
 * A fake action: started by its POST, it answers each poll with the next of `statuses`, and
 * the last one after. Its record's `href` is another host's, as teta-wot's follows `Host`: the
 * client must not follow it.
 */
function action(statuses: InvocationStatus[], parts: Partial<InvocationRecord> = {}) {
  let polls = 0
  const record = (status: InvocationStatus) => ({
    ...invocationRecord(ID, status, parts),
    href: `http://elsewhere.test${AT}`,
  })
  const server = fakeServer({
    'POST /api/v1/stage/move': () => json(record('pending'), 201),
    'POST /api/v1/stage/home': () => json(record('pending'), 201),
    [`GET ${AT}`]: () => json(record(statuses[Math.min(polls++, statuses.length - 1)]!)),
    [`DELETE ${AT}`]: () => json(null),
  })
  const client = new Client({ root: ROOT, fetch: server.fetch })
  return { server, client, thing: consume(client, 'stage', stage), polls: () => polls }
}

async function failure(promise: Promise<unknown>): Promise<ApiError> {
  const error = await promise.then(
    () => undefined,
    (reason: unknown) => reason,
  )
  expect(error).toBeInstanceOf(Error)
  return error as ApiError
}

describe('an invocation', () => {
  it('is posted, then polled at its form’s address, each wait half as long again, to 1 s', async () => {
    const statuses: InvocationStatus[] = [...Array<InvocationStatus>(10).fill('running')]
    const { server, thing } = action([...statuses, 'completed'], { output: { x: 1 } })
    const invocation = await thing.invokeAction('move', { x: 1 })
    expect(server.received[0]!.body).toBe('{"x":1}')
    // Each wait, as the poll after it came: rounded as the client rounds it.
    const waits: number[] = []
    while (!invocation.ended) {
      const before = server.received.length
      waits.push(await timeUntil(() => server.received.length > before))
    }
    expect(waits).toEqual([50, 75, 113, 169, 253, 380, 570, 854, 1000, 1000, 1000])
    expect(waits[0]).toBe(FIRST_POLL)
    expect(Math.max(...waits)).toBe(LONGEST_POLL)
    expect(
      server.received.slice(1).every((r) => r.url.href === `${ROOT}action_invocations/${ID}`),
    ).toBe(true)
    expect(await invocation.output()).toEqual({ x: 1 })
  })

  it('sends an empty object to an action whose input is one, and nothing to one without', async () => {
    const { server, thing } = action(['completed'])
    await thing.invokeAction('move')
    await thing.invokeAction('home')
    expect(server.received.filter((r) => r.method === 'POST').map((r) => r.body)).toEqual([
      '{}',
      undefined,
    ])
  })

  it('tells each record it reads', async () => {
    const { thing } = action(['running', 'completed'])
    const seen: string[] = []
    const invocation = await thing.invokeAction(
      'move',
      {},
      { onUpdate: (r) => seen.push(r.status) },
    )
    await tick(1000)
    await invocation.done
    expect(seen).toEqual(['running', 'completed'])
  })

  it('fails as its problem says: failed, busy, or cancelled', async () => {
    const failed = action(['error'], {
      error: { title: 'InvocationError', status: 500, detail: 'hardware: the stage stalled' },
    })
    const one = await failed.thing.invokeAction('move', {})
    await tick(100)
    expect(await failure(one.output())).toMatchObject({ kind: 'failed', reason: 'hardware' })

    const busy = action(['error'], {
      error: { title: 'GlobalLockBusyError', status: 409, detail: 'busy: a scan is running' },
    })
    const two = await busy.thing.invokeAction('move', {})
    await tick(100)
    expect(await failure(two.output())).toMatchObject({ kind: 'busy', status: 409 })

    const cancelled = action(['cancelled'])
    const three = await cancelled.thing.invokeAction('move', {})
    await tick(100)
    expect(await failure(three.output())).toMatchObject({ kind: 'cancelled' })
  })

  it('is refused at its start as the service refuses it', async () => {
    const { server, thing } = action(['completed'])
    server.routes.set('POST /api/v1/stage/move', () =>
      json({ detail: [{ loc: ['body', 'x'], msg: 'Field required', type: 'missing' }] }, 422),
    )
    expect(await failure(thing.run('move', {}))).toMatchObject({
      kind: 'invalid',
      message: 'x: Field required',
    })
  })

  it('outlasts a poll with no answer, or one of 5xx, and ends at a 404', async () => {
    const { server, thing } = action(['running', 'running', 'completed'])
    const invocation = await thing.invokeAction('move', {})
    await tick(50) // the first poll: running
    server.kill()
    await tick(75 + 113) // two polls, unanswered
    server.revive()
    server.routes.set(`GET ${AT}`, () => problem(503, 'Unavailable', 'restarting'))
    await tick(169)
    server.routes.set(`GET ${AT}`, () => json(invocationRecord(ID, 'completed')))
    await tick(253)
    expect((await invocation.done).status).toBe('completed')

    const gone = action(['running'])
    const lost = await gone.thing.invokeAction('move', {})
    gone.server.routes.set(`GET ${AT}`, () => json({ detail: 'Not Found' }, 404))
    await tick(50)
    expect(await failure(lost.done)).toMatchObject({ kind: 'refused', status: 404 })
  })

  it('is cancelled by its address, and one that has ended is left as it is', async () => {
    const { server, thing } = action(['running'])
    const invocation = await thing.invokeAction('move', {})
    await invocation.cancel()
    expect(server.requests(`DELETE ${AT}`)).toHaveLength(1)
    // teta-wot answers 503 for an invocation that has ended, and 404 for one it doesn't keep.
    server.routes.set(`DELETE ${AT}`, () => problem(503, 'Ended', 'it has ended'))
    await invocation.cancel()
    server.routes.set(`DELETE ${AT}`, () => json({ detail: 'Not Found' }, 404))
    await invocation.cancel()
    server.routes.set(`DELETE ${AT}`, () => problem(500, 'Internal', 'internal: oops'))
    expect(await failure(invocation.cancel())).toMatchObject({ kind: 'server' })
    invocation.stop()
  })

  it('stops being followed, and goes on running, when its follower stops', async () => {
    const { server, thing } = action(['running'])
    const controller = new AbortController()
    const invocation = await thing.invokeAction('move', {}, { signal: controller.signal })
    await tick(50)
    controller.abort()
    expect(await failure(invocation.done)).toMatchObject({ kind: 'aborted' })
    const polls = server.requests(`GET ${AT}`).length
    await tick(10_000)
    expect(server.requests(`GET ${AT}`)).toHaveLength(polls)
    expect(server.requests(`DELETE ${AT}`)).toHaveLength(0)
    const other = await thing.invokeAction('move', {})
    other.stop()
    expect(await failure(other.done)).toMatchObject({ kind: 'aborted' })
  })

  it('follows the ones still running', async () => {
    const { server, thing } = action(['running', 'completed'])
    server.routes.set('GET /api/v1/stage/move', [
      invocationRecord('a', 'completed'),
      { ...invocationRecord(ID, 'running'), input: undefined, output: undefined, log: undefined },
    ])
    const ongoing = await thing.ongoing('move')
    expect(ongoing.map((one) => one.id)).toEqual([ID])
    await tick(200)
    expect((await ongoing[0]!.done).status).toBe('completed')
  })
})

describe('a run', () => {
  it('answers the action’s output', async () => {
    const { thing } = action(['running', 'completed'], { output: 42 })
    const run = thing.run('move', {})
    await tick(200)
    expect(await run).toBe(42)
  })

  it('cancels the action when it is given up, unless it has ended', async () => {
    const { server, thing } = action(['running'])
    const controller = new AbortController()
    const run = failure(thing.run('move', {}, { signal: controller.signal }))
    await tick(60)
    controller.abort()
    expect(await run).toMatchObject({ kind: 'aborted' })
    expect(server.requests(`DELETE ${AT}`)).toHaveLength(1)

    // Ended in the time of a wait: a last look finds it, and nothing is cancelled.
    const quick = action(['running'])
    const stop = new AbortController()
    const given = failure(quick.thing.run('move', {}, { signal: stop.signal }))
    await tick(60)
    quick.server.routes.set(`GET ${AT}`, () => json(invocationRecord(ID, 'completed')))
    stop.abort()
    expect(await given).toMatchObject({ kind: 'aborted' })
    expect(quick.server.requests(`DELETE ${AT}`)).toHaveLength(0)
  })

  it('lets go of its caller’s signal once it ends', async () => {
    const { thing } = action(['running', 'completed'], { output: 42 })
    // A signal that lasts as long as a page, for every run the page makes.
    const page = new AbortController()
    const added = vi.spyOn(page.signal, 'addEventListener')
    const removed = vi.spyOn(page.signal, 'removeEventListener')
    for (let i = 0; i < 3; i++) {
      const run = thing.run('move', {}, { signal: page.signal })
      await tick(200)
      expect(await run).toBe(42)
    }
    const aborts = (calls: readonly (readonly unknown[])[]) =>
      calls.filter(([type]) => type === 'abort').map(([, listener]) => listener)
    expect(aborts(added.mock.calls).length).toBeGreaterThan(0)
    expect(aborts(removed.mock.calls)).toEqual(expect.arrayContaining(aborts(added.mock.calls)))
  })

  it('is given up while its POST has no answer yet', async () => {
    const server = fakeServer({ 'POST /api/v1/stage/move': () => never() })
    const client = new Client({ root: ROOT, fetch: server.fetch })
    const controller = new AbortController()
    const run = failure(
      consume(client, 'stage', stage).run('move', {}, { signal: controller.signal }),
    )
    await tick(10)
    controller.abort()
    expect(await run).toMatchObject({ kind: 'aborted' })
    expect(server.received.map((r: Received) => r.method)).toEqual(['POST'])
  })
})
