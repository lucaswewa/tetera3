// The service, as the live image's tests have it (P1.20): a stub of teta-wot on a port the system
// picks, which the test's cookie names to the dev server (vite.config.ts), as P1.12's stub is
// (e2e/server-ui/stub.ts). It serves the instrument's `preview` Thing as P1.23 is to (ADR-0021):
// its two MJPEG streams, whose frames the test gives, and its stream of events, which tells the
// capture's; and, when a test asks, a binary WebSocket, which the test's page answers with
// Playwright's `routeWebSocket`, as Vite's proxy would send it on. A stub, not the service: the
// service's streams come with P1.23, and a route that Playwright fulfils can't hold a stream open.
import { test as base } from '@playwright/test'
import { createServer, type IncomingMessage, type Server, type ServerResponse } from 'node:http'
import type { AddressInfo } from 'node:net'

/** The cookie that names a test's service to the dev server, by its port on 127.0.0.1. */
const COOKIE = 'tetera-service'

/** Where teta-wot serves the API. */
const PREFIX = '/api/v1'

/** The preview's MJPEG streams: the full one, which a live image shows unless told, and the small. */
export const STREAMS = ['lores_mjpeg_stream', 'mjpeg_stream'] as const

/** Its WebSocket's name, when it has one. */
export const SOCKET = 'stream'

/** The capture's event, as the live image follows it (src/features/live-image/flash.ts). */
export const CAPTURED = 'captured'

/** What the stub serves. */
export interface StubOptions {
  /** Whether the preview has its binary WebSocket. */
  readonly socket: boolean
}

/** The `preview` Thing's description, as teta-wot's HTTP binding writes it. */
function describePreview(origin: string, { socket }: StubOptions): object {
  const path = `${PREFIX}/preview/`
  return {
    title: 'preview',
    base: `${origin}/`,
    events: {
      [CAPTURED]: {
        title: CAPTURED,
        forms: [
          {
            href: `${path}${CAPTURED}`,
            op: ['subscribeevent', 'unsubscribeevent'],
            subprotocol: 'sse',
          },
        ],
      },
    },
    links: [
      ...STREAMS.map((stream) => ({
        href: `${path}${stream}`,
        rel: 'alternate',
        type: 'multipart/x-mixed-replace',
      })),
      ...(socket
        ? [
            {
              href: `${path}${SOCKET}`,
              rel: 'alternate',
              type: 'application/octet-stream',
              subprotocol: 'websocket',
            },
          ]
        : []),
    ],
    forms: [
      {
        href: `${path}events`,
        op: ['subscribeallevents', 'unsubscribeallevents'],
        subprotocol: 'sse',
      },
    ],
  }
}

/** The stub. */
export class PreviewStub {
  readonly #server: Server
  readonly #options: StubOptions
  /** The MJPEG streams open, by name. */
  readonly #watching = new Map<string, Set<ServerResponse>>()
  /** How many times each MJPEG stream was asked for, by name. */
  readonly #asked = new Map<string, number>()
  /** The streams of events open. */
  readonly #events = new Set<ServerResponse>()
  #frame: Buffer | undefined

  private constructor(options: StubOptions) {
    this.#options = options
    this.#server = createServer((request, response) => this.#answer(request, response))
  }

  /** A stub, listening on a port the system picks. */
  static async start(options: StubOptions): Promise<PreviewStub> {
    const stub = new PreviewStub(options)
    await new Promise<void>((resolve) => stub.#server.listen(0, '127.0.0.1', resolve))
    return stub
  }

  /** Its port. */
  get port(): number {
    return (this.#server.address() as AddressInfo).port
  }

  get #origin(): string {
    return `http://127.0.0.1:${this.port}`
  }

  /** Stops it, its streams and all. */
  async stop(): Promise<void> {
    this.#server.closeAllConnections()
    await new Promise((resolve) => this.#server.close(resolve))
  }

  /** How many watch MJPEG stream `stream` now. */
  watching(stream = 'mjpeg_stream'): number {
    return this.#watching.get(stream)?.size ?? 0
  }

  /** How many times MJPEG stream `stream` was asked for. */
  asked(stream = 'mjpeg_stream'): number {
    return this.#asked.get(stream) ?? 0
  }

  /** How many follow the preview's events now. */
  get following(): number {
    return this.#events.size
  }

  /**
   * Gives the streams `jpeg`, and sends it to each who watches, as a camera's frame; sent again
   * with none given. Each who comes to watch is sent the last at once.
   */
  frame(jpeg?: Buffer): void {
    if (jpeg !== undefined) this.#frame = jpeg
    for (const watchers of this.#watching.values()) {
      for (const stream of watchers) this.#sendFrame(stream)
    }
  }

  /** Sends the preview's event `event`, as a Thing that has captured does. */
  send(event: string = CAPTURED, data: unknown = null): void {
    for (const stream of this.#events) {
      stream.write(`event: ${event}\ndata: ${JSON.stringify(data)}\n\n`)
    }
  }

  #sendFrame(stream: ServerResponse): void {
    const jpeg = this.#frame
    if (jpeg === undefined) return
    stream.write(`--frame\r\nContent-Type: image/jpeg\r\nContent-Length: ${jpeg.length}\r\n\r\n`)
    stream.write(jpeg)
    stream.write('\r\n')
  }

  #answer(request: IncomingMessage, response: ServerResponse): void {
    const path = new URL(request.url ?? '/', this.#origin).pathname
    const json = (body: unknown, status = 200) => {
      response.writeHead(status, { 'Content-Type': 'application/json' })
      response.end(JSON.stringify(body))
    }
    if (request.method !== 'GET') return json({ detail: 'Method Not Allowed' }, 405)
    if (path === `${PREFIX}/things/`) return json({ preview: `${this.#origin}${PREFIX}/preview/` })
    if (path === `${PREFIX}/thing_descriptions/`) {
      return json({ preview: describePreview(this.#origin, this.#options) })
    }
    const stream = STREAMS.find((name) => path === `${PREFIX}/preview/${name}`)
    if (stream !== undefined) return this.#watch(stream, response)
    if (path === `${PREFIX}/preview/events`) return this.#follow(response)
    return json({ detail: 'Not Found' }, 404)
  }

  /** An MJPEG stream, open until the page lets it go. */
  #watch(stream: string, response: ServerResponse): void {
    this.#asked.set(stream, this.asked(stream) + 1)
    response.writeHead(200, { 'Content-Type': 'multipart/x-mixed-replace; boundary=frame' })
    // The dev server's proxy sends the headers on only with the body's first bytes: a
    // preamble, which a reader skips, opens the stream before its first frame.
    response.write('\r\n')
    const watchers = this.#watching.get(stream) ?? new Set()
    this.#watching.set(stream, watchers)
    watchers.add(response)
    response.once('close', () => watchers.delete(response))
    this.#sendFrame(response)
  }

  /** The stream of the preview's events, open until the page lets it go. */
  #follow(response: ServerResponse): void {
    response.writeHead(200, { 'Content-Type': 'text/event-stream', 'Cache-Control': 'no-cache' })
    // A comment, as teta-wot's keep-alives are, so the dev server's proxy sends the headers on.
    response.write(': open\n\n')
    this.#events.add(response)
    response.once('close', () => this.#events.delete(response))
  }
}

/** What starts every preview frame's header (ADR-0023). */
const MAGIC = 'TPV1'

/** The header's length, as the service writes it now. */
const HEADER = 96

/** The latency's value before any frame was acknowledged. */
const NO_LATENCY = 0xffff_ffff

/**
 * A preview frame, as the service sends it on its WebSocket (ADR-0023, decision 16): its 96-byte
 * header, every number little-endian, then `jpeg`, `width` × `height`.
 */
export function previewFrame(
  sequence: number,
  jpeg: Buffer,
  width: number,
  height: number,
): Buffer {
  const header = Buffer.alloc(HEADER)
  header.write(MAGIC, 0, 'latin1')
  header.writeUInt16LE(HEADER, 4)
  header.writeUInt16LE(1, 6)
  header.writeBigUInt64LE(BigInt(sequence), 8)
  header.writeBigUInt64LE(85_090_000_000n, 16)
  header.writeBigUInt64LE(85_100_000_000n, 24)
  header.writeBigUInt64LE(1_797_023_718_078_577n, 32)
  header.writeBigUInt64LE(1_797_023_718_099_583n, 40)
  header.writeUInt32LE(width, 48)
  header.writeUInt32LE(height, 52)
  header.writeUInt8(80, 56)
  header.writeUInt32LE(jpeg.length, 60)
  header.writeUInt32LE(NO_LATENCY, 64)
  return Buffer.concat([header, jpeg])
}

/** The live image's tests' `test`: each with a stub of its own, named by its cookie. */
export const test = base.extend<{ stub: PreviewStub; socket: boolean }>({
  socket: [false, { option: true }],
  stub: async ({ context, baseURL, socket }, use) => {
    if (baseURL === undefined) {
      throw new Error('the tests have no baseURL: see playwright.config.ts')
    }
    const stub = await PreviewStub.start({ socket })
    await context.addCookies([{ name: COOKIE, value: String(stub.port), url: baseURL }])
    try {
      await use(stub)
    } finally {
      await stub.stop()
    }
  },
})

export { expect } from '@playwright/test'
