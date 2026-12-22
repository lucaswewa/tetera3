// @vitest-environment node
// MJPEG streams to their viewers (ADR-0022): one request for every viewer of a stream, each
// frame decoded once, the newest winning, no faster than the cap, and each viewer told the
// stream's state.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { Client, FIRST_RETRY } from './client'
import { FRAMES_LINGER, frameCounts, watchFrames, type FrameState } from './frames'
import { ROOT, fakeServer, jpeg, json, type FakeMjpegStream, type Received } from './testing'

beforeEach(() => {
  vi.useFakeTimers({
    toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval', 'performance', 'Date'],
  })
})
afterEach(() => {
  vi.useRealTimers()
})

const tick = (ms = 0) => vi.advanceTimersByTimeAsync(ms)

/** A decoded frame, as a test sees it: the JPEG's own number, and whether it was closed. */
interface Frame {
  readonly n: number
  closed: boolean
}

function camera() {
  const streams: FakeMjpegStream[] = []
  const server = fakeServer({
    'GET /api/v1/camera/preview': (r: Received) => {
      const stream = server.mjpegStream(r)
      streams.push(stream)
      return stream.response
    },
  })
  const client = new Client({ root: ROOT, fetch: server.fetch })
  const decoded: number[] = []
  /** Decodes a fake JPEG by its number; 0 is a broken one. */
  const decode = async (bytes: Uint8Array<ArrayBuffer>) => {
    const n = bytes[2]!
    if (n === 0) throw new Error('broken')
    decoded.push(n)
    const frame: Frame = { n, closed: false }
    return Object.assign(frame, {
      close: () => {
        frame.closed = true
      },
    }) as unknown as ImageBitmap
  }
  return { server, client, streams, decoded, decode, url: new URL('camera/preview', ROOT) }
}

describe('watchFrames', () => {
  it('shares one request, decodes each frame once, and tells every viewer', async () => {
    const { server, client, streams, decoded, decode, url } = camera()
    const shown: string[] = []
    const viewer = (name: string) => ({
      onFrame: (frame: ImageBitmap) => {
        const seen = frame as unknown as Frame
        expect(seen.closed).toBe(false)
        shown.push(`${name}:${seen.n}`)
      },
    })
    const leaveA = watchFrames(client, url, viewer('a'), { decode })
    const leaveB = watchFrames(client, url, viewer('b'), { decode })
    await tick()
    streams[0]!.push(jpeg(1))
    await tick(100)
    expect(server.received).toHaveLength(1)
    expect(decoded).toEqual([1])
    expect(shown).toEqual(['a:1', 'b:1'])
    leaveA()
    leaveB()
  })

  it('lets the newest frame win, and counts the ones it drops', async () => {
    const { client, streams, decoded, decode, url } = camera()
    const shown: number[] = []
    watchFrames(client, url, { onFrame: (f) => shown.push((f as unknown as Frame).n) }, { decode })
    await tick()
    streams[0]!.push(jpeg(1))
    await tick()
    // Three frames come before the next may be shown: only the newest is.
    streams[0]!.push(jpeg(2))
    streams[0]!.push(jpeg(3))
    streams[0]!.push(jpeg(4))
    await tick(100)
    expect(shown).toEqual([1, 4])
    expect(decoded).toEqual([1, 4])
    expect(frameCounts(client, url)).toEqual({ received: 4, shown: 2, dropped: 2, broken: 0 })
  })

  it('shows no more frames a second than its cap', async () => {
    const { client, streams, decode, url } = camera()
    const times: number[] = []
    watchFrames(
      client,
      url,
      { onFrame: () => times.push(performance.now()) },
      { decode, maxFps: 10 },
    )
    await tick()
    for (let i = 1; i <= 5; i++) {
      streams[0]!.push(jpeg(i))
      await tick(20)
    }
    await tick(1000)
    const gaps = times.slice(1).map((time, i) => time - times[i]!)
    expect(gaps.length).toBeGreaterThan(0)
    for (const gap of gaps) expect(gap).toBeGreaterThanOrEqual(100)
  })

  it('skips a frame that can’t be decoded', async () => {
    const { client, streams, decode, url } = camera()
    const shown: number[] = []
    watchFrames(client, url, { onFrame: (f) => shown.push((f as unknown as Frame).n) }, { decode })
    await tick()
    streams[0]!.push(jpeg(0))
    await tick(100)
    streams[0]!.push(jpeg(5))
    await tick(100)
    expect(shown).toEqual([5])
    expect(frameCounts(client, url)?.broken).toBe(1)
  })

  it('tells each viewer the stream’s state: connecting, live, and error while it fails', async () => {
    const { server, client, streams, decode, url } = camera()
    const states: FrameState[] = []
    watchFrames(
      client,
      url,
      { onFrame: () => undefined, onState: (s) => states.push(s) },
      { decode },
    )
    expect(states).toEqual(['connecting'])
    await tick()
    streams[0]!.push(jpeg(1))
    await tick()
    expect(states).toEqual(['connecting', 'live'])
    server.routes.set('GET /api/v1/camera/preview', () => json({ detail: 'Bad Gateway' }, 502))
    streams[0]!.fail()
    await tick()
    expect(states).toEqual(['connecting', 'live', 'error'])
    const late: FrameState[] = []
    watchFrames(client, url, { onFrame: () => undefined, onState: (s) => late.push(s) })
    expect(late).toEqual(['error'])
    server.routes.set('GET /api/v1/camera/preview', (r: Received) => {
      const stream = server.mjpegStream(r)
      streams.push(stream)
      return stream.response
    })
    await tick(FIRST_RETRY * 4)
    streams.at(-1)!.push(jpeg(2))
    await tick()
    expect(states.at(-1)).toBe('live')
  })

  it('lets go of a stream the service refused: the next viewer asks again', async () => {
    const { server, client, streams, decode, url } = camera()
    server.routes.set('GET /api/v1/camera/preview', () => json({ detail: 'Not Found' }, 404))
    const states: FrameState[] = []
    // A viewer who stays, as a page does while its Thing comes back.
    const leaveFirst = watchFrames(
      client,
      url,
      { onFrame: () => undefined, onState: (s) => states.push(s) },
      { decode },
    )
    await tick()
    expect(states).toEqual(['connecting', 'error'])
    expect(frameCounts(client, url)).toBeUndefined()
    server.routes.set('GET /api/v1/camera/preview', (r: Received) => {
      const stream = server.mjpegStream(r)
      streams.push(stream)
      return stream.response
    })
    const shown: number[] = []
    const onFrame = (frame: ImageBitmap) => shown.push((frame as unknown as Frame).n)
    watchFrames(client, url, { onFrame }, { decode })
    await tick()
    expect(streams).toHaveLength(1)
    streams[0]!.push(jpeg(1))
    await tick()
    expect(shown).toEqual([1])
    // The first viewer leaves at last: the stream it had is let go, not the one now shared.
    leaveFirst()
    await tick(FRAMES_LINGER)
    expect(frameCounts(client, url)).toMatchObject({ shown: 1 })
    watchFrames(client, url, { onFrame: () => undefined })
    await tick()
    expect(streams).toHaveLength(1)
  })

  it('stops its request once its last viewer has been gone for the linger', async () => {
    const { client, streams, decode, url } = camera()
    const leave = watchFrames(client, url, { onFrame: () => undefined }, { decode })
    await tick()
    leave()
    leave()
    await tick(FRAMES_LINGER / 2)
    // A viewer that comes back within the linger keeps the request.
    const back = watchFrames(client, url, { onFrame: () => undefined })
    await tick(FRAMES_LINGER)
    expect(streams).toHaveLength(1)
    expect(streams[0]!.open).toBe(true)
    back()
    await tick(FRAMES_LINGER)
    expect(streams[0]!.open).toBe(false)
    expect(frameCounts(client, url)).toBeUndefined()
  })
})
