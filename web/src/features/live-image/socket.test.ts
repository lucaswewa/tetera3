// The live image's WebSocket (ADR-0023), after Tetera's preview stream's tests
// (`web/src/api/preview/stream.test.ts`), on P1.10's fake WebSockets: the whole state sent as it
// opens and as it changes; each frame drawn, then acknowledged, never before; the newest frame
// winning; a JPEG that doesn't decode passed over and acknowledged; opened again after a drop,
// with nothing from before drawn; a refusal told; a message that isn't a frame stopping it; and
// nothing drawn once it is closed.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { Client, FIRST_RETRY, MAX_FPS, type FrameState } from '../../api'
import { ROOT, fakeServer, fakeSockets, type FakeSocket } from '../../api/testing'
import type { FrameHeader } from './header'
import { PreviewSocket, type PreviewAsk } from './socket'
import { FakeBitmap, frameBytes } from './testing'

const STREAM_URL = new URL('ws://tetera.test/api/v1/preview/stream')
const ASK: PreviewAsk = { width: 1024, height: 704 }

/** A decode by hand: each one waits until the test lets it end, as a decode that takes time. */
interface Decoding {
  readonly jpeg: Uint8Array
  readonly bitmap: FakeBitmap
  done(): void
  fail(): void
}

let sockets: FakeSocket[]
let client: Client
let decoding: Decoding[]
/** Each frame drawn: its bitmap, its header, and as it was drawn, whether the bitmap was closed
 * and the last frame acknowledged. */
let drawn: {
  bitmap: FakeBitmap
  header: FrameHeader
  closedThen: boolean
  ackedThen: unknown
}[]
let states: [FrameState, string | undefined][]
let opened: PreviewSocket[]

beforeEach(() => {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'performance'] })
  const fake = fakeSockets()
  sockets = fake.sockets
  client = new Client({ root: ROOT, fetch: fakeServer().fetch, openSocket: fake.open })
  decoding = []
  drawn = []
  states = []
  opened = []
})
afterEach(() => {
  for (const socket of opened) socket.close()
  vi.useRealTimers()
})

/** A socket to the preview, whose decodes the test ends, one by one. */
function open(ask: PreviewAsk = ASK, decodeAtOnce = false): PreviewSocket {
  const socket = new PreviewSocket(
    client,
    STREAM_URL,
    {
      onFrame: (bitmap, header) => {
        const fake = bitmap as unknown as FakeBitmap
        const ackedThen = said(sockets.at(-1)).at(-1)?.ack
        drawn.push({ bitmap: fake, header, closedThen: fake.closed, ackedThen })
      },
      onState: (state, why) => states.push([state, why]),
    },
    ask,
    {
      decode: (jpeg) =>
        new Promise<ImageBitmap>((resolve, reject) => {
          const bitmap = new FakeBitmap(456, 304)
          const one: Decoding = {
            jpeg,
            bitmap,
            done: () => resolve(bitmap as unknown as ImageBitmap),
            fail: () => reject(new DOMException('The source image could not be decoded.')),
          }
          decoding.push(one)
          if (decodeAtOnce) one.done()
        }),
    },
  )
  opened.push(socket)
  return socket
}

/** What was sent on `socket`, each message read. */
const said = (socket: FakeSocket | undefined) =>
  (socket?.sent ?? []).map((text) => JSON.parse(text) as Record<string, unknown>)

/** Promises' callbacks run, without time going by. */
const turn = () => vi.advanceTimersByTimeAsync(0)

describe('the preview’s WebSocket', () => {
  it('sends its whole state as it opens: the viewport, and the most frames a second', async () => {
    const socket = open()
    expect(sockets.map((s) => s.url)).toEqual(['ws://tetera.test/api/v1/preview/stream'])
    expect(sockets[0]!.binaryType).toBe('arraybuffer')
    expect(socket.asked).toEqual({ width: 1024, height: 704, max_rate: MAX_FPS })
    sockets[0]!.open()
    expect(said(sockets[0])).toEqual([{ width: 1024, height: 704, max_rate: 30 }])
    expect(states, 'nothing told before a frame is drawn').toEqual([])
  })

  it('draws each frame, then acknowledges it, never before', async () => {
    open()
    sockets[0]!.open()
    sockets[0]!.message(frameBytes({ sequence: 5, jpeg: Uint8Array.of(0xff, 0xd8, 5, 0xff, 0xd9) }))
    await turn()
    expect(decoding.map((d) => [...d.jpeg])).toEqual([[0xff, 0xd8, 5, 0xff, 0xd9]])
    expect(said(sockets[0]), 'not acknowledged while it decodes').toHaveLength(1)
    decoding[0]!.done()
    await turn()
    expect(drawn.map((d) => [d.header.sequence, d.closedThen])).toEqual([[5, false]])
    expect(drawn[0]!.ackedThen, 'not acknowledged as it was drawn').toBeUndefined()
    expect(drawn[0]!.bitmap.closed, 'closed once drawn').toBe(true)
    expect(said(sockets[0]).at(-1)).toEqual({ width: 1024, height: 704, max_rate: 30, ack: 5 })
    expect(states).toEqual([['live', undefined]])
    sockets[0]!.message(frameBytes({ sequence: 6 }))
    await turn()
    decoding[1]!.done()
    await turn()
    expect(said(sockets[0]).map((m) => m.ack)).toEqual([undefined, 5, 6])
    expect(drawn[1]!.ackedThen, 'the frame before it, as it was drawn').toBe(5)
    expect(states, 'live told once').toEqual([['live', undefined]])
  })

  it('draws the newest frame: one that comes while another decodes replaces any waiting', async () => {
    const socket = open()
    sockets[0]!.open()
    for (const sequence of [1, 2, 3]) sockets[0]!.message(frameBytes({ sequence }))
    await turn()
    expect(decoding, 'one decode at a time').toHaveLength(1)
    decoding[0]!.done()
    await turn()
    expect(decoding).toHaveLength(2)
    decoding[1]!.done()
    await turn()
    expect(drawn.map((d) => d.header.sequence)).toEqual([1, 3])
    // An acknowledgement acknowledges every frame before it: 3 says 2 too.
    expect(said(sockets[0]).map((m) => m.ack)).toEqual([undefined, 1, 3])
    expect(socket.counts).toEqual({ received: 3, shown: 2, replaced: 1, broken: 0 })
  })

  it('passes over a JPEG that doesn’t decode, and acknowledges it, so the service goes on', async () => {
    const socket = open()
    sockets[0]!.open()
    sockets[0]!.message(frameBytes({ sequence: 1 }))
    await turn()
    decoding[0]!.fail()
    await turn()
    expect(drawn).toEqual([])
    expect(said(sockets[0]).map((m) => m.ack)).toEqual([undefined, 1])
    sockets[0]!.message(frameBytes({ sequence: 2 }))
    await turn()
    decoding[1]!.done()
    await turn()
    expect(drawn.map((d) => d.header.sequence)).toEqual([2])
    expect(socket.counts).toEqual({ received: 2, shown: 1, replaced: 0, broken: 1 })
  })

  it('asks for a new viewport at once, the last frame drawn with it, and only when it is new', async () => {
    const socket = open(ASK, true)
    sockets[0]!.open()
    sockets[0]!.message(frameBytes({ sequence: 9 }))
    await turn()
    socket.ask({ width: 1024, height: 704 })
    socket.ask({ width: 1024, height: 704, max_rate: MAX_FPS })
    expect(said(sockets[0])).toHaveLength(2)
    socket.ask({ width: 2048, height: 1408 })
    expect(said(sockets[0]).at(-1)).toEqual({ width: 2048, height: 1408, max_rate: 30, ack: 9 })
    socket.ask({ width: 2048, height: 1408, quality: 50, max_rate: 10 })
    expect(said(sockets[0]).at(-1)).toEqual({
      width: 2048,
      height: 1408,
      quality: 50,
      max_rate: 10,
      ack: 9,
    })
  })

  it('opens again after a drop, sends its state afresh, and draws nothing from before', async () => {
    const socket = open()
    sockets[0]!.open()
    sockets[0]!.message(frameBytes({ sequence: 1 }))
    await turn()
    decoding[0]!.done()
    await turn()
    sockets[0]!.message(frameBytes({ sequence: 2 }))
    sockets[0]!.message(frameBytes({ sequence: 3 }))
    await turn()
    sockets[0]!.drop()
    expect(states.at(-1)).toEqual(['connecting', undefined])
    // The frame decoding as it dropped, decoded after: let go, not drawn.
    decoding[1]!.done()
    await turn()
    expect(drawn.map((d) => d.header.sequence)).toEqual([1])
    expect(decoding[1]!.bitmap.closed).toBe(true)
    expect(decoding, 'the frame waiting is dropped with the socket').toHaveLength(2)
    await vi.advanceTimersByTimeAsync(FIRST_RETRY)
    expect(sockets).toHaveLength(2)
    sockets[1]!.open()
    expect(said(sockets[1]), 'the service forgot the frames drawn').toEqual([
      { width: 1024, height: 704, max_rate: 30 },
    ])
    sockets[1]!.message(frameBytes({ sequence: 1 }))
    await turn()
    decoding[2]!.done()
    await turn()
    expect(drawn.map((d) => d.header.sequence)).toEqual([1, 1])
    expect(said(sockets[1]).at(-1)).toEqual({ width: 1024, height: 704, max_rate: 30, ack: 1 })
    expect(states.map(([state]) => state)).toEqual(['live', 'connecting', 'live'])
    expect(socket.counts.shown).toBe(2)
  })

  it('tells what the service refused, and goes on with what it took', async () => {
    open(ASK, true)
    sockets[0]!.open()
    sockets[0]!.message('{"error":"width: 9000 is more than 8192"}')
    expect(states).toEqual([
      ['error', 'the service refused what was asked: width: 9000 is more than 8192'],
    ])
    sockets[0]!.message(frameBytes({ sequence: 4 }))
    await turn()
    expect(drawn.map((d) => d.header.sequence)).toEqual([4])
    expect(states.at(-1)).toEqual(['live', undefined])
  })

  it('stops at a message that isn’t a frame it can read, and says why', async () => {
    open()
    sockets[0]!.open()
    sockets[0]!.message(frameBytes({ magic: 'TPV2' }))
    expect(states).toEqual([['error', 'a message that isn\'t a preview frame: it starts "TPV2"']])
    expect(sockets[0]!.closed?.code).toBe(1000)
    await vi.advanceTimersByTimeAsync(FIRST_RETRY * 4)
    expect(sockets, 'not opened again').toHaveLength(1)
    expect(decoding).toEqual([])
  })

  it('draws nothing once it is closed, and closes a frame decoded after', async () => {
    const socket = open()
    sockets[0]!.open()
    sockets[0]!.message(frameBytes({ sequence: 1 }))
    await turn()
    socket.close()
    expect(sockets[0]!.closed?.code).toBe(1000)
    decoding[0]!.done()
    await turn()
    expect(drawn).toEqual([])
    expect(decoding[0]!.bitmap.closed).toBe(true)
    sockets[0]!.message(frameBytes({ sequence: 2 }))
    await turn()
    expect(decoding, 'nothing after it is closed').toHaveLength(1)
  })
})
