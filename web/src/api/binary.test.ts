// @vitest-environment node
// Binary streams (ADR-0022): a WebSocket of binary messages, its parameters sent at each
// opening, a refusal told, and the socket opened again after it closes; and the service's token
// (ADR-0033), its first message, waited for, refused with 1008, and forgotten as the browser signs
// out.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { BinaryStream, POLICY_VIOLATION, type BinaryState } from './binary'
import { Client, FIRST_RETRY, LONGEST_RETRY } from './client'
import { ROOT, describeThing, fakeSockets, memoryStorage, timeUntil } from './testing'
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

const tick = (ms = 0) => vi.advanceTimersByTimeAsync(ms)

const camera = describeThing('camera', { binary: { frames: { type: 'object' } } })

function open(parameters?: { every: number }) {
  const { open, sockets } = fakeSockets()
  const client = new Client({ root: ROOT, openSocket: open })
  const url = consume(client, 'camera', camera).binaryUrl('frames')
  const told = { messages: [] as number[], refused: [] as string[], states: [] as BinaryState[] }
  const stream = new BinaryStream(
    client,
    url,
    {
      message: (data) => told.messages.push(new Uint8Array(data)[0]!),
      refused: (why) => told.refused.push(why),
      state: (state) => told.states.push(state),
    },
    parameters,
  )
  return { client, stream, sockets, told }
}

const bytes = (n: number) => Uint8Array.of(n).buffer

describe('a binary stream', () => {
  it('opens its link’s WebSocket for array buffers, and sends its parameters at once', () => {
    const { stream, sockets, told } = open({ every: 2 })
    expect(sockets).toHaveLength(1)
    expect(sockets[0]!.url).toBe('ws://tetera.test/api/v1/camera/frames')
    expect(sockets[0]!.binaryType).toBe('arraybuffer')
    sockets[0]!.open()
    expect(sockets[0]!.sent).toEqual(['{"every":2}'])
    sockets[0]!.message(bytes(7))
    expect(told.messages).toEqual([7])
    expect([stream.state, told.states]).toEqual(['open', ['open']])
  })

  it('sends new parameters when open, keeps them for the next opening otherwise', () => {
    const { stream, sockets } = open()
    stream.set({ every: 1 })
    sockets[0]!.open()
    expect(sockets[0]!.sent).toEqual(['{"every":1}'])
    stream.set({ every: 3 })
    expect(sockets[0]!.sent).toEqual(['{"every":1}', '{"every":3}'])
    expect(stream.parameters).toEqual({ every: 3 })
  })

  it('tells a refusal in the service’s words, and nothing of other text', () => {
    const { sockets, told } = open({ every: -1 })
    sockets[0]!.open()
    sockets[0]!.message('{"error":"invalid parameters: every must be positive"}')
    sockets[0]!.message('not JSON')
    sockets[0]!.message('{"other":1}')
    expect(told.refused).toEqual(['invalid parameters: every must be positive'])
  })

  it('opens again after it closes, waiting longer each time, and its parameters with it', async () => {
    const { sockets, told } = open({ every: 2 })
    sockets[0]!.open()
    const times: number[] = []
    for (let i = 0; i < 6; i++) {
      sockets.at(-1)!.drop()
      const before = sockets.length
      times.push(await timeUntil(() => sockets.length > before))
    }
    expect(times).toEqual([250, 500, 1000, 2000, 4000, LONGEST_RETRY])
    sockets.at(-1)!.open()
    expect(sockets.at(-1)!.sent).toEqual(['{"every":2}'])
    // Connecting from the first close until it opens again: a state is told as it changes.
    expect(told.states).toEqual(['open', 'connecting', 'open'])
  })

  it('waits the first wait again once messages come', async () => {
    const { sockets } = open()
    for (let i = 0; i < 3; i++) {
      sockets.at(-1)!.drop()
      await tick(LONGEST_RETRY)
    }
    sockets.at(-1)!.open()
    sockets.at(-1)!.message(bytes(1))
    sockets.at(-1)!.drop()
    const before = sockets.length
    await tick(FIRST_RETRY)
    expect(sockets.length).toBe(before + 1)
  })

  it('opens at once when the client is woken', async () => {
    const { client, sockets } = open()
    sockets[0]!.drop()
    await tick(FIRST_RETRY)
    sockets[1]!.drop()
    await tick(100)
    expect(sockets).toHaveLength(2)
    client.wake()
    await tick()
    expect(sockets).toHaveLength(3)
  })

  it('closes for good: its socket closed, and none opened again', async () => {
    const { stream, sockets, told } = open()
    sockets[0]!.open()
    stream.close()
    stream.close()
    expect(sockets[0]!.closed).toEqual({ code: 1000, reason: 'no one follows the stream' })
    await tick(60_000)
    expect(sockets).toHaveLength(1)
    expect(told.states).toEqual(['open', 'closed'])
    // Closed while it waits to open again, it doesn't.
    const other = open()
    other.sockets[0]!.drop()
    other.stream.close()
    await tick(60_000)
    expect(other.sockets).toHaveLength(1)
  })
})

describe('the token', () => {
  /** The token a test's service asks for. */
  const SECRET = 's3cret'
  const asking = {
    camera: describeThing(
      'camera',
      { binary: { frames: { type: 'object' } } },
      { security: 'token' },
    ),
  }

  /**
   * A stream of a service that asks for the token if `wanted`, its client keeping `kept`, with
   * the parameters `{"every": 1}`.
   */
  function guarded(kept?: string, wanted = true) {
    const { open, sockets } = fakeSockets()
    const storage = memoryStorage(kept === undefined ? {} : { [TOKEN_KEY]: kept })
    const token = new Token({ storage, events: null })
    if (wanted) token.describe(asking)
    const client = new Client({ root: ROOT, openSocket: open, token })
    const url = consume(client, 'camera', camera).binaryUrl('frames')
    const states: BinaryState[] = []
    const stream = new BinaryStream(client, url, { state: (s) => states.push(s) }, { every: 1 })
    return { token, stream, sockets, states }
  }

  const first = (token: string) => `{"authorization":"Bearer ${token}"}`

  it('is sent first, before the parameters, while the service asks for one', () => {
    const { sockets, stream } = guarded(SECRET)
    sockets[0]!.open()
    expect(sockets[0]!.sent).toEqual([first(SECRET), '{"every":1}'])
    expect(stream.state).toBe('open')
  })

  it('isn’t sent to a service that asks for none, though one is kept', () => {
    const { sockets } = guarded(SECRET, false)
    sockets[0]!.open()
    expect(sockets[0]!.sent).toEqual(['{"every":1}'])
  })

  it('is waited for before the socket opens, while none is kept', async () => {
    const { sockets, token, stream } = guarded()
    await tick(60_000)
    expect([sockets.length, stream.state, token.asked.value]).toEqual([0, 'connecting', 'missing'])
    token.give(SECRET)
    await tick()
    expect(sockets).toHaveLength(1)
    sockets[0]!.open()
    expect(sockets[0]!.sent).toEqual([first(SECRET), '{"every":1}'])
  })

  it('refused with 1008 is asked for, and the socket opens again with the next', async () => {
    const { sockets, token, states } = guarded('old')
    sockets[0]!.open()
    sockets[0]!.drop(POLICY_VIOLATION)
    await tick(60_000)
    expect([sockets.length, token.kept.value, token.asked.value]).toEqual([1, false, 'refused'])
    expect(states).toEqual(['open', 'connecting'])
    token.give(SECRET)
    await tick()
    expect(sockets).toHaveLength(2)
    sockets[1]!.open()
    expect(sockets[1]!.sent).toEqual([first(SECRET), '{"every":1}'])
  })

  it('is sent at once, kept, when a socket that gave none is closed with 1008', async () => {
    const { sockets, token } = guarded(SECRET, false)
    sockets[0]!.open()
    sockets[0]!.drop(POLICY_VIOLATION)
    await tick()
    // The token kept wasn't refused, as it wasn't sent: the socket opens again with it at once.
    expect([sockets.length, token.wanted.value, token.kept.value]).toEqual([2, true, true])
    sockets[1]!.open()
    expect(sockets[1]!.sent[0]).toBe(first(SECRET))
  })

  it('forgotten as the browser signs out, closes the socket, to open with the next', async () => {
    const { sockets, token } = guarded(SECRET)
    sockets[0]!.open()
    token.forget()
    expect(sockets[0]!.closed).toEqual({ code: 1000, reason: 'the browser signed out' })
    await tick(60_000)
    expect([sockets.length, token.asked.value]).toEqual([1, 'signed-out'])
    token.give('next')
    await tick()
    expect(sockets).toHaveLength(2)
    sockets[1]!.open()
    expect(sockets[1]!.sent[0]).toBe(first('next'))
  })

  it('leaves a socket that gave none open as the browser signs out', () => {
    const { sockets, token } = guarded(undefined, false)
    sockets[0]!.open()
    token.give(SECRET)
    token.forget()
    expect(sockets[0]!.closed).toBeUndefined()
  })

  it('is waited for no longer once the stream is closed', async () => {
    const { sockets, token, stream } = guarded()
    expect(token.waiting).toBe(1)
    stream.close()
    await tick()
    expect(token.waiting).toBe(0)
    token.give(SECRET)
    await tick(60_000)
    expect(sockets).toHaveLength(0)
  })
})
