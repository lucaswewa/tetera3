// @vitest-environment node
// The client (ADR-0022), against the fake service: its requests, their bodies, limits and
// failures; its streams, which break and are followed again, alone or shared; and the service's
// token on the lab's network (ADR-0033), given, waited for, checked and forgotten.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  Client,
  FIRST_RETRY,
  LINGER,
  OCTET_STREAM,
  STEADY,
  TIME_LIMIT,
  TOKEN_CHECK,
  filenameOf,
  type ClientOptions,
} from './client'
import { ApiError } from './errors'
import type { SseMessage } from './sse'
import {
  ROOT,
  describeThing,
  fakeServer,
  jpeg,
  json,
  memoryStorage,
  never,
  timeUntil,
  type FakeEventStream,
  type Received,
  type Route,
} from './testing'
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

function connect(routes: Record<string, Route> = {}, options: ClientOptions = {}) {
  const server = fakeServer(routes)
  const client = new Client({ root: ROOT, fetch: server.fetch, ...options })
  return { server, client }
}

async function failure(promise: Promise<unknown>): Promise<ApiError> {
  const error = await promise.then(
    () => undefined,
    (reason: unknown) => reason,
  )
  expect(error).toBeInstanceOf(Error)
  return error as ApiError
}

const stage = describeThing('stage', { properties: { step: { type: 'integer' } } })
const url = (path: string) => new URL(path, ROOT)

describe('requests', () => {
  it('reads the descriptions and the list of Things, at the API’s root', async () => {
    const { client, server } = connect({
      'GET /api/v1/thing_descriptions/': { stage },
      'GET /api/v1/things/': { stage: `${ROOT}stage/` },
    })
    expect(await client.descriptions()).toEqual({ stage })
    expect(await client.things()).toEqual({ stage: `${ROOT}stage/` })
    expect(server.received[0]!.headers.get('Accept')).toBe('application/json')
  })

  it('sends any JSON value as the body, false and 0 too, and none when left out', async () => {
    const { client, server } = connect({
      'PUT /api/v1/stage/step': () => new Response(null, { status: 201 }),
      'GET /api/v1/stage/step': 5,
    })
    for (const body of [false, 0, null, '', { a: 1 }]) {
      expect(await client.request(url('stage/step'), { method: 'PUT', body })).toBeNull()
    }
    expect(server.received.map((r) => r.body)).toEqual(['false', '0', 'null', '""', '{"a":1}'])
    expect(server.received[0]!.headers.get('Content-Type')).toBe('application/json')
    expect(await client.request(url('stage/step'))).toBe(5)
    expect(server.received.at(-1)!.body).toBeUndefined()
    expect(server.received.at(-1)!.headers.has('Content-Type')).toBe(false)
  })

  it('answers JSON read, text as it is, and null for nothing', async () => {
    const { client } = connect({
      'GET /api/v1/a': { a: 1 },
      'GET /api/v1/b': () => new Response('plain', { headers: { 'Content-Type': 'text/plain' } }),
      'GET /api/v1/c': () => new Response(null, { status: 204 }),
      'GET /api/v1/d': () => new Response('{', { headers: { 'Content-Type': 'application/json' } }),
    })
    expect(await client.request(url('a'))).toEqual({ a: 1 })
    expect(await client.request(url('b'))).toBe('plain')
    expect(await client.request(url('c'))).toBeNull()
    expect(await failure(client.request(url('d')))).toMatchObject({ kind: 'server' })
  })

  it('adds the header hook’s headers to every request, its streams’ too', async () => {
    const headers = () => ({ Authorization: 'Bearer token' })
    const { client, server } = connect(
      {
        'GET /api/v1/stage/step': 1,
        'GET /api/v1/stage/properties': (r: Received) => server.eventStream(r).response,
      },
      { headers },
    )
    await client.request(url('stage/step'))
    const stop = client.events(url('stage/properties'), () => undefined)
    await tick()
    expect(server.received.map((r) => r.headers.get('Authorization'))).toEqual([
      'Bearer token',
      'Bearer token',
    ])
    stop()
  })

  it('gives up at the time limit, and at its caller’s abort, each its own way', async () => {
    const { client } = connect({ 'GET /api/v1/slow': () => never() })
    const late = failure(client.request(url('slow'), { timeLimit: 100 }))
    await tick(99)
    await tick(1)
    expect(await late).toMatchObject({ kind: 'timeout' })

    const controller = new AbortController()
    const given = failure(client.request(url('slow'), { signal: controller.signal }))
    await tick(50)
    controller.abort()
    expect(await given).toMatchObject({ kind: 'aborted' })

    // By default, the time limit is TIME_LIMIT's.
    const unanswered = failure(client.request(url('slow')))
    await tick(TIME_LIMIT)
    expect(await unanswered).toMatchObject({ kind: 'timeout' })
  })

  it('tells of trouble: no answer, or one of 5xx, but not a refusal or an abort', async () => {
    const { client, server } = connect({
      'GET /api/v1/fault': () => json({ detail: 'hardware: stalled' }, 500),
      'GET /api/v1/slow': () => never(),
    })
    const troubles: string[] = []
    const leave = client.onTrouble((error) => troubles.push(error.kind))
    await failure(client.request(url('fault')))
    await failure(client.request(url('missing')))
    await failure(client.request(url('slow'), { signal: AbortSignal.abort() }))
    server.kill()
    await failure(client.request(url('fault')))
    expect(troubles).toEqual(['server', 'network'])
    leave()
    await failure(client.request(url('fault')))
    expect(troubles).toHaveLength(2)
  })

  it('downloads a file, named as the service names it, or by its URL’s last part', async () => {
    const { client } = connect({
      'GET /api/v1/blob/1': () => new Response('zip'),
      'GET /api/v1/captures/1/zip': () =>
        new Response(new Blob(['PK'], { type: 'application/zip' }), {
          headers: {
            'Content-Disposition': `attachment; filename="Niere _7_.zip"; filename*=UTF-8''Niere%20%227%22.zip`,
          },
        }),
    })
    const plain = await client.download(url('blob/1'))
    expect([await plain.text(), plain.name]).toEqual(['zip', '1'])
    const named = await client.download(url('captures/1/zip'))
    expect([await named.text(), named.name, named.type]).toEqual([
      'PK',
      'Niere "7".zip',
      'application/zip',
    ])
  })
})

describe('a file’s name', () => {
  it('is the Content-Disposition’s: in UTF-8, or plain, quoted or not', () => {
    expect(filenameOf('attachment; filename="capture 1.zip"')).toBe('capture 1.zip')
    expect(filenameOf('attachment; filename=log.txt')).toBe('log.txt')
    expect(filenameOf(`attachment; filename="a.zip"; filename*=UTF-8''%C3%A9t%C3%A9.zip`)).toBe(
      'été.zip',
    )
    expect(filenameOf('attachment; filename="say \\"hi\\".txt"')).toBe('say "hi".txt')
    expect(filenameOf(`attachment; filename*=UTF-8''%E0%A4%A; filename="plain.zip"`)).toBe(
      'plain.zip',
    )
    expect(filenameOf('attachment')).toBeUndefined()
    expect(filenameOf(null)).toBeUndefined()
  })
})

describe('streams', () => {
  it('follows server-sent events, split between chunks, until stopped', async () => {
    let stream!: FakeEventStream
    const { client, server } = connect({
      'GET /api/v1/stage/properties': (r: Received) => (stream = server.eventStream(r)).response,
    })
    const messages: SseMessage[] = []
    let opened = 0
    const stop = client.events(url('stage/properties'), (m) => messages.push(m), {
      onOpen: () => (opened += 1),
    })
    await tick()
    expect([opened, client.openStreams]).toEqual([1, 1])
    expect(server.received[0]!.headers.get('Accept')).toBe('text/event-stream')
    stream.raw('event: step\ndata: {"x":')
    stream.raw(' 1}\nid: 1\n\n')
    stream.send(2, 'step')
    await tick()
    expect(messages.map((m) => [m.event, JSON.parse(m.data)])).toEqual([
      ['step', { x: 1 }],
      ['step', 2],
    ])
    stop()
    await tick()
    expect(server.received[0]!.signal?.aborted).toBe(true)
    expect(client.openStreams).toBe(0)
  })

  it('follows a stream again after it breaks, waiting longer each time', async () => {
    let attempt = 0
    let stream!: FakeEventStream
    const { client, server } = connect({
      'GET /api/v1/stage/properties': (r: Received) => {
        attempt += 1
        if (attempt === 2) return json({ detail: 'Restarting' }, 503)
        if (attempt === 3) throw new TypeError('Failed to fetch')
        stream = server.eventStream(r)
        stream.send(attempt)
        if (attempt === 1) stream.end()
        return stream.response
      },
    })
    const values: unknown[] = []
    const errors: string[] = []
    const troubles: string[] = []
    client.onTrouble((e) => troubles.push(e.kind))
    const stop = client.events(url('stage/properties'), (m) => values.push(JSON.parse(m.data)), {
      onError: (error) => errors.push(error.kind),
    })
    await tick() // attempt 1: a value, then the stream ends
    expect(values).toEqual([1])
    await tick(FIRST_RETRY - 1)
    expect(server.received).toHaveLength(1)
    await tick(1) // attempt 2, 250 ms later: 503
    expect(server.received).toHaveLength(2)
    await tick(499)
    expect(server.received).toHaveLength(2)
    await tick(1) // attempt 3, 500 ms later: no answer
    await tick(1000) // attempt 4, 1 s later: open
    expect(values).toEqual([1, 4])
    expect(errors).toEqual(['network', 'server', 'network'])
    expect(troubles).toEqual(['network', 'server', 'network'])
    stop()
  })

  it('gives up on an answer that trying again won’t change', async () => {
    const { client, server } = connect({
      'GET /api/v1/stage/properties': () => json({ detail: 'Not observable' }, 403),
    })
    const ended: number[] = []
    client.events(url('stage/properties'), () => undefined, {
      onEnd: (error) => ended.push(error.status!),
    })
    await tick(60_000)
    expect(server.received).toHaveLength(1)
    expect(ended).toEqual([403])
  })

  it('waits no longer than 5 s, and the first wait again after a steady stream', async () => {
    let stream: FakeEventStream | undefined
    const { client, server } = connect({
      'GET /api/v1/s': (r: Received) => (stream = server.eventStream(r)).response,
    })
    client.events(url('s'), () => undefined)
    await tick()
    const times: number[] = []
    for (let i = 0; i < 7; i++) {
      stream!.fail()
      const before = server.received.length
      times.push(await timeUntil(() => server.received.length > before))
    }
    expect(times).toEqual([250, 500, 1000, 2000, 4000, 5000, 5000])
    // Open for 5 s, it is steady: the next wait is the first again.
    await tick(STEADY)
    stream!.fail()
    const before = server.received.length
    await tick(FIRST_RETRY)
    expect(server.received.length).toBe(before + 1)
  })

  it('opens at once, its wait cut short, when the client is woken', async () => {
    const { client, server } = connect({
      'GET /api/v1/s': () => json({ detail: 'Bad Gateway' }, 502),
    })
    client.events(url('s'), () => undefined)
    await tick(250 + 500 + 1000)
    expect(server.received).toHaveLength(4)
    client.wake()
    await tick()
    expect(server.received).toHaveLength(5)
  })

  it('gives a stream’s answer the time limit, and its body none', async () => {
    let quiet = true
    let stream: FakeEventStream | undefined
    const { client, server } = connect({
      'GET /api/v1/s': (r: Received) =>
        quiet ? never() : (stream = server.eventStream(r)).response,
    })
    const errors: string[] = []
    client.events(url('s'), () => undefined, { onError: (e) => errors.push(e.kind) })
    await tick(TIME_LIMIT)
    expect(errors).toEqual(['timeout'])
    quiet = false
    await tick(FIRST_RETRY)
    expect(stream?.open).toBe(true)
    await tick(TIME_LIMIT * 3)
    expect(stream?.open).toBe(true)
    expect(errors).toEqual(['timeout'])
  })

  it('reads MJPEG frames, and refuses an answer that is no MJPEG stream', async () => {
    let plain = false
    const { client, server } = connect({
      'GET /api/v1/camera/preview': (r: Received) => {
        if (plain) return new Response('no', { headers: { 'Content-Type': 'text/plain' } })
        const stream = server.mjpegStream(r)
        stream.push(jpeg(1))
        stream.push(jpeg(2))
        return stream.response
      },
    })
    const frames: number[][] = []
    const stop = client.frames(url('camera/preview'), (frame) => frames.push([...frame]))
    await tick()
    expect(frames).toEqual([[...jpeg(1)], [...jpeg(2)]])
    expect(server.received[0]!.headers.get('Accept')).toBe('multipart/x-mixed-replace')
    stop()
    plain = true
    const ended: string[] = []
    client.frames(url('camera/preview'), () => undefined, { onEnd: (e) => ended.push(e.kind) })
    await tick(10_000)
    expect(ended).toEqual(['refused'])
    expect(server.received).toHaveLength(2)
  })
})

describe('shared streams', () => {
  function shared() {
    const streams: FakeEventStream[] = []
    const { client, server } = connect({
      'GET /api/v1/stage/properties': (r: Received) => {
        const stream = server.eventStream(r)
        streams.push(stream)
        return stream.response
      },
    })
    return { client, server, streams }
  }

  it('shares one request among its followers, and tells a late one it is open', async () => {
    const { client, server, streams } = shared()
    const told: string[] = []
    const leaveA = client.listen(url('stage/properties'), {
      message: (m) => told.push(`a:${m.data}`),
      opened: () => told.push('a:opened'),
    })
    await tick()
    const leaveB = client.listen(url('stage/properties'), {
      message: (m) => told.push(`b:${m.data}`),
      opened: () => told.push('b:opened'),
    })
    streams[0]!.send(1)
    await tick()
    expect(told).toEqual(['a:opened', 'b:opened', 'a:1', 'b:1'])
    expect([server.received.length, client.openStreams]).toEqual([1, 1])
    leaveA()
    leaveB()
    leaveB() // leaving twice changes nothing
    await tick(LINGER - 1)
    expect(streams[0]!.open).toBe(true)
    await tick(1)
    expect(streams[0]!.open).toBe(false)
    expect(client.openStreams).toBe(0)
  })

  it('keeps its request for a follower who comes back within the linger', async () => {
    const { client, server, streams } = shared()
    client.listen(url('stage/properties'), {})()
    await tick(LINGER / 2)
    const leave = client.listen(url('stage/properties'), {})
    await tick(LINGER * 2)
    expect(server.received).toHaveLength(1)
    expect(streams[0]!.open).toBe(true)
    leave()
  })

  it('tells each follower when it breaks, and when the service refuses it', async () => {
    const { client, server, streams } = shared()
    const told: string[] = []
    client.listen(url('stage/properties'), {
      opened: () => told.push('opened'),
      broke: (e) => told.push(`broke:${e.kind}`),
      ended: (e) => told.push(`ended:${e.status}`),
    })
    await tick()
    streams[0]!.fail()
    await tick(FIRST_RETRY)
    expect(told).toEqual(['opened', 'broke:network', 'opened'])
    server.routes.set('GET /api/v1/stage/properties', () => json({ detail: 'Not Found' }, 404))
    streams[1]!.end()
    // The second wait is twice the first.
    await tick(2 * FIRST_RETRY)
    expect(told).toEqual(['opened', 'broke:network', 'opened', 'broke:network', 'ended:404'])
    // A new follower starts a new request.
    client.listen(url('stage/properties'), {})
    await tick()
    expect(server.received).toHaveLength(4)
  })
})

describe('waits', () => {
  it('are let go once over, however each ended: its time, a wake, or its signal', async () => {
    const { client } = connect()
    const timed = client.pause(100)
    expect(client.waiting).toBe(1)
    await tick(100)
    await timed
    const woken = client.pause(60_000)
    client.wake()
    await woken
    const controller = new AbortController()
    const given = client.pause(60_000, controller.signal).catch(() => 'given up')
    controller.abort()
    expect(await given).toBe('given up')
    expect(client.waiting).toBe(0)
  })

  it('leave nothing behind a stream that is followed again and again', async () => {
    const { client } = connect({ 'GET /api/v1/s': () => json({ detail: 'Bad Gateway' }, 502) })
    const stop = client.events(url('s'), () => undefined)
    await tick(60_000)
    // One wait at a time: the one before its next try.
    expect(client.waiting).toBe(1)
    stop()
    await tick()
    expect(client.waiting).toBe(0)
  })
})

describe('bodies of bytes', () => {
  it('are sent as they are: a blob of its own type, bytes of none, or as told', async () => {
    const { client, server } = connect({ 'PUT /api/v1/upload': () => json({ laid: true }) })
    const png = new Blob([Uint8Array.of(0x89, 0x50)], { type: 'image/png' })
    const buffer = Uint8Array.of(1, 2, 3).buffer
    const put = (init: Parameters<Client['request']>[1]) =>
      client.request(url('upload'), { method: 'PUT', ...init })
    expect(await put({ bytes: png })).toEqual({ laid: true })
    await put({ bytes: new Blob([Uint8Array.of(1)]) })
    await put({ bytes: buffer })
    await put({ bytes: png, contentType: 'application/zip' })
    expect(server.received.map((r) => r.headers.get('Content-Type'))).toEqual([
      'image/png',
      OCTET_STREAM,
      OCTET_STREAM,
      'application/zip',
    ])
    expect(server.received[0]!.bytes).toBe(png)
    expect(server.received[0]!.body).toBeUndefined()
    expect(server.received[2]!.bytes).toBe(buffer)
  })

  it('are never sent beside a body of JSON', async () => {
    const { client, server } = connect()
    const both = client.request(url('upload'), { method: 'PUT', body: 1, bytes: new Blob([]) })
    await expect(both).rejects.toBeInstanceOf(TypeError)
    expect(server.received).toHaveLength(0)
  })

  it('may take as long as they take, told no time limit', async () => {
    const { client } = connect({ 'PUT /api/v1/upload': () => never() })
    const controller = new AbortController()
    const sent = failure(
      client.request(url('upload'), {
        method: 'PUT',
        bytes: new Blob([Uint8Array.of(1)]),
        timeLimit: Infinity,
        signal: controller.signal,
      }),
    )
    await tick(10 * TIME_LIMIT)
    controller.abort()
    expect(await sent).toMatchObject({ kind: 'aborted' })
  })
})

describe('the token', () => {
  /** The token a test's service asks for. */
  const SECRET = 's3cret'

  /**
   * A service on the lab's network, which asks for `SECRET`, and its client, which keeps `kept`
   * in a storage of the test's own.
   */
  function guarded(routes: Record<string, Route> = {}, kept?: string, options: ClientOptions = {}) {
    const storage = memoryStorage(kept === undefined ? {} : { [TOKEN_KEY]: kept })
    const token = new Token({ storage, events: null })
    const { client, server } = connect(routes, { token, ...options })
    server.token = SECRET
    return { client, server, token, storage }
  }

  const asking = { stage: describeThing('stage', {}, { security: 'token' }) }
  const authorization = (server: { received: Received[] }) =>
    server.received.map((r) => r.headers.get('Authorization'))

  it('is given on every call and every stream, beside the header hook’s headers', async () => {
    const { client, server } = guarded(
      {
        'GET /api/v1/stage/step': 1,
        'GET /api/v1/stage/properties': (r: Received) => server.eventStream(r).response,
      },
      SECRET,
      { headers: () => ({ 'X-Tab': 'one' }) },
    )
    expect(await client.request(url('stage/step'))).toBe(1)
    const stop = client.events(url('stage/properties'), () => undefined)
    await tick()
    expect(authorization(server)).toEqual([`Bearer ${SECRET}`, `Bearer ${SECRET}`])
    expect(server.received.map((r) => r.headers.get('X-Tab'))).toEqual(['one', 'one'])
    stop()
  })

  it('changes nothing on loopback, where the service asks for none and none is kept', async () => {
    const { client, server } = connect({
      'GET /api/v1/thing_descriptions/': { stage: describeThing('stage', {}) },
      'GET /api/v1/stage/step': 1,
    })
    await client.descriptions()
    expect(await client.request(url('stage/step'))).toBe(1)
    expect(authorization(server)).toEqual([null, null])
    expect([client.token.wanted.value, client.token.asked.value]).toEqual([false, undefined])
  })

  it('is wanted as the descriptions say, which anyone may read', async () => {
    const { client, token } = guarded({ 'GET /api/v1/thing_descriptions/': asking })
    expect(await client.descriptions()).toEqual(asking)
    expect([token.wanted.value, token.asked.value]).toEqual([true, 'missing'])
  })

  it('is waited for by a call refused without it, which goes again once it is given', async () => {
    const { client, server, token } = guarded({
      'PUT /api/v1/stage/step': () => new Response(null, { status: 201 }),
    })
    const troubles: string[] = []
    client.onTrouble((error) => troubles.push(error.kind))
    const call = client.request(url('stage/step'), { method: 'PUT', body: 5 })
    // However long it takes: the wait has no time limit, only its caller's abort.
    await tick(3 * TIME_LIMIT)
    expect([token.asked.value, token.waiting, server.received.length]).toEqual(['missing', 1, 1])
    token.give(SECRET)
    expect(await call).toBeNull()
    expect(authorization(server)).toEqual([null, `Bearer ${SECRET}`])
    expect(server.received.map((r) => r.body)).toEqual(['5', '5'])
    // A refusal is no trouble: the service answered.
    expect(troubles).toEqual([])
  })

  it('is forgotten when refused, which is said, and the call goes again with the next', async () => {
    const { client, server, token, storage } = guarded({ 'GET /api/v1/stage/step': 2 }, 'old')
    const call = client.request(url('stage/step'))
    await tick()
    expect([token.kept.value, token.asked.value]).toEqual([false, 'refused'])
    expect(storage.kept.has(TOKEN_KEY)).toBe(false)
    token.give(SECRET)
    expect(await call).toBe(2)
    expect(authorization(server)).toEqual(['Bearer old', `Bearer ${SECRET}`])
  })

  it('sends the bytes of a call refused again as they were', async () => {
    const { client, server, token } = guarded({ 'PUT /api/v1/upload': () => json({ laid: true }) })
    const file = new Blob([Uint8Array.of(7)], { type: 'image/png' })
    const call = client.request(url('upload'), { method: 'PUT', bytes: file, timeLimit: Infinity })
    await tick()
    token.give(SECRET)
    expect(await call).toEqual({ laid: true })
    expect(server.received.map((r) => r.bytes)).toEqual([file, file])
    expect(server.received[1]!.headers.get('Content-Type')).toBe('image/png')
  })

  it('is waited for no longer once its caller gives up', async () => {
    const { client, token } = guarded({ 'GET /api/v1/stage/step': 2 })
    const controller = new AbortController()
    const call = failure(client.request(url('stage/step'), { signal: controller.signal }))
    await tick()
    expect(token.waiting).toBe(1)
    controller.abort()
    const error = await call
    expect(error).toBeInstanceOf(ApiError)
    expect(error).toMatchObject({ kind: 'aborted' })
    expect(token.waiting).toBe(0)
  })

  describe('signing in', () => {
    const check = `GET /api/v1/${TOKEN_CHECK}`

    it('keeps a token the service takes, and lets what waits go on with it', async () => {
      const { client, server, token, storage } = guarded({
        [check]: [],
        'GET /api/v1/stage/step': 3,
      })
      const call = client.request(url('stage/step'))
      await tick()
      expect(await client.signIn(`  ${SECRET}\n`)).toBe('taken')
      expect(storage.kept.get(TOKEN_KEY)).toBe(SECRET)
      expect(await call).toBe(3)
      const asked = server.received.find((r) => r.url.pathname.endsWith(TOKEN_CHECK))
      expect(asked?.headers.get('Authorization')).toBe(`Bearer ${SECRET}`)
      expect(token.asked.value).toBeUndefined()
    })

    it('keeps nothing of a token the service refuses, nor of none', async () => {
      const { client, server, token, storage } = guarded({ [check]: [] })
      void client.request(url('stage/step'))
      await tick()
      expect(await client.signIn('wrong')).toBe('refused')
      expect(await client.signIn('   ')).toBe('refused')
      expect([token.kept.value, token.asked.value, token.waiting]).toEqual([false, 'missing', 1])
      expect(storage.kept.size).toBe(0)
      // The empty one never reached the service.
      expect(server.received).toHaveLength(2)
    })

    it('can’t say, and keeps nothing, when the service doesn’t answer or fails', async () => {
      const { client, server, token } = guarded({
        [check]: () => json({ detail: 'internal' }, 500),
      })
      expect(await failure(client.signIn(SECRET))).toMatchObject({ kind: 'server' })
      server.kill()
      expect(await failure(client.signIn(SECRET))).toMatchObject({ kind: 'network' })
      expect(token.kept.value).toBe(false)
    })
  })

  describe('streams', () => {
    it('follows one refused without it again once it is given, and not before', async () => {
      const { client, server, token } = guarded({
        'GET /api/v1/stage/properties': (r: Received) => server.eventStream(r).response,
      })
      const errors: string[] = []
      let opened = 0
      client.events(url('stage/properties'), () => undefined, {
        onOpen: () => (opened += 1),
        onError: (e) => errors.push(e.kind),
      })
      await tick(60_000)
      expect([errors, opened, server.received.length]).toEqual([['unauthenticated'], 0, 1])
      expect(token.asked.value).toBe('missing')
      token.give(SECRET)
      await tick()
      expect([opened, server.received.length]).toEqual([1, 2])
      expect(authorization(server)).toEqual([null, `Bearer ${SECRET}`])
    })

    it('ends one opened with the token as the browser signs out, until the next', async () => {
      let stream: FakeEventStream | undefined
      const { client, server, token } = guarded(
        {
          'GET /api/v1/stage/properties': (r: Received) =>
            (stream = server.eventStream(r)).response,
        },
        SECRET,
      )
      token.describe(asking)
      const errors: ApiError[] = []
      client.events(url('stage/properties'), () => undefined, { onError: (e) => errors.push(e) })
      await tick()
      expect(stream?.open).toBe(true)
      token.forget()
      await tick(60_000)
      expect(stream?.open).toBe(false)
      expect(errors.map((e) => e.kind)).toEqual(['unauthenticated'])
      expect([token.asked.value, server.received.length]).toEqual(['signed-out', 1])
      token.give(SECRET)
      await tick()
      expect([stream?.open, server.received.length]).toEqual([true, 2])
    })

    it('follows one again at once, signed out of a service that asks for no token', async () => {
      // A token kept from before, which the service, which asks for none, doesn't read.
      const storage = memoryStorage({ [TOKEN_KEY]: 'old' })
      const token = new Token({ storage, events: null })
      const { client, server } = connect(
        {
          'GET /api/v1/thing_descriptions/': { stage: describeThing('stage', {}) },
          'GET /api/v1/stage/properties': (r: Received) => server.eventStream(r).response,
        },
        { token },
      )
      await client.descriptions()
      client.events(url('stage/properties'), () => undefined)
      await tick()
      token.forget()
      await tick()
      expect(server.received.map((r) => r.headers.get('Authorization'))).toEqual([
        'Bearer old',
        'Bearer old',
        null,
      ])
      expect([token.wanted.value, token.asked.value, token.waiting]).toEqual([false, undefined, 0])
    })

    it('leaves one opened without the token as the browser signs out', async () => {
      const { client, server, token } = guarded()
      server.token = undefined
      server.routes.set('GET /api/v1/s', (r: Received) => server.eventStream(r).response)
      client.events(url('s'), () => undefined)
      await tick()
      token.give(SECRET)
      token.forget()
      await tick(60_000)
      expect(server.received).toHaveLength(1)
    })

    it('tells a shared stream’s followers it broke for want of the token', async () => {
      const { client, server, token } = guarded({
        'GET /api/v1/stage/properties': (r: Received) => server.eventStream(r).response,
      })
      const told: string[] = []
      client.listen(url('stage/properties'), {
        opened: () => told.push('opened'),
        broke: (e) => told.push(`broke:${e.kind}`),
        ended: (e) => told.push(`ended:${e.kind}`),
      })
      await tick()
      token.give(SECRET)
      await tick()
      expect(told).toEqual(['broke:unauthenticated', 'opened'])
    })
  })
})
