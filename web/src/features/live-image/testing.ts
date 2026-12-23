// The live image in a unit test (P1.20): the fake service of P1.10 (src/api/testing.ts) with the
// instrument's `preview` Thing, whose MJPEG streams, stream of events and WebSockets a test writes
// to; frames' headers, and their bytes as the service sends them, ported from Tetera's
// `web/test/preview.ts`; a decoder, bitmaps and the page's observers, by hand; and a component
// mounted as the app has it, with Pinia and the fake service's client.
import { createPinia, setActivePinia } from 'pinia'
import { vi } from 'vitest'
import { createApp, defineComponent, h, reactive, type Component } from 'vue'
import { Client, provideClient, useConnectionStore } from '../../api'
import {
  ROOT,
  describeThing,
  fakeServer,
  fakeSockets,
  json,
  type FakeEventStream,
  type FakeMjpegStream,
  type FakeServer,
  type FakeSocket,
  type FakeThing,
} from '../../api/testing'
import type { Size } from './fit'
import { HEADER, MAGIC, JPEG as JPEG_FORMAT, type FrameHeader } from './header'

/** The latency's value in a header before any frame was acknowledged. */
const NO_LATENCY = 0xffff_ffff

/** A frame's header, as `readFrame` gives it. */
export function header(given: Partial<FrameHeader> = {}): FrameHeader {
  return {
    sequence: 0,
    exposureStart: 85_090_000_000,
    exposureEnd: 85_100_000_000,
    exposureEndUtc: 1_797_023_718_078_577,
    sentUtc: 1_797_023_718_099_583,
    width: 456,
    height: 304,
    quality: 80,
    lowered: false,
    latency: undefined,
    shown: undefined,
    ...given,
  }
}

/** What a frame's bytes say, beyond its header: how they may be wrong. */
export interface Bytes extends Partial<FrameHeader> {
  readonly magic?: string
  /** The header's length: 96, 72, 64, or more. */
  readonly length?: number
  readonly format?: number
  /** The JPEG's length, as the header says it. */
  readonly payload?: number
  /** The flags' byte, whole. */
  readonly flags?: number
  readonly jpeg?: Uint8Array
}

/** A frame's bytes, as the service sends them. */
export function frameBytes(given: Bytes = {}): ArrayBuffer {
  const said = header(given)
  const length = given.length ?? HEADER
  const jpeg = given.jpeg ?? Uint8Array.of(0xff, 0xd8, 1, 2, 3, 0xff, 0xd9)
  const message = new ArrayBuffer(length + jpeg.length)
  const view = new DataView(message)
  const magic = given.magic ?? MAGIC
  for (let i = 0; i < 4; i += 1) view.setUint8(i, magic.charCodeAt(i))
  view.setUint16(4, length, true)
  view.setUint16(6, given.format ?? JPEG_FORMAT, true)
  view.setBigUint64(8, BigInt(said.sequence), true)
  view.setBigUint64(16, BigInt(said.exposureStart), true)
  view.setBigUint64(24, BigInt(said.exposureEnd), true)
  view.setBigUint64(32, BigInt(said.exposureEndUtc), true)
  view.setBigUint64(40, BigInt(said.sentUtc), true)
  view.setUint32(48, said.width, true)
  view.setUint32(52, said.height, true)
  view.setUint8(56, said.quality)
  view.setUint8(57, given.flags ?? (said.lowered ? 1 : 0))
  view.setUint32(60, given.payload ?? jpeg.length, true)
  if (length >= 68) {
    const latency = said.latency === undefined ? NO_LATENCY : Math.round(said.latency * 1000)
    view.setUint32(64, latency, true)
  }
  if (length >= HEADER) {
    const { frame, region } = said.shown ?? {
      frame: { width: 0, height: 0 },
      region: { x: 0, y: 0, width: 0, height: 0 },
    }
    const values = [frame.width, frame.height, region.x, region.y, region.width, region.height]
    values.forEach((value, i) => view.setUint32(72 + 4 * i, value, true))
  }
  new Uint8Array(message, length).set(jpeg)
  return message
}

/** A bitmap by hand, that knows whether it was closed. */
export class FakeBitmap {
  readonly width: number
  readonly height: number
  closed = false

  constructor(width = 456, height = 304) {
    this.width = width
    this.height = height
  }

  close(): void {
    this.closed = true
  }
}

/** A bitmap by hand, as the page's decoder gives one. */
export function bitmap(width?: number, height?: number): FakeBitmap & ImageBitmap {
  return new FakeBitmap(width, height) as FakeBitmap & ImageBitmap
}

/** A JPEG the decoder by hand can't decode: it knows it by its length. */
export const BROKEN = Uint8Array.of(0xff, 0xd8, 0xff, 0x00, 0xff, 0xd9)

/**
 * The page's decoder, `createImageBitmap`, by hand: each JPEG a bitmap of `size`, and `BROKEN`
 * refused, as a browser refuses what isn't an image. Each bitmap made is kept, so that a test
 * sees whether it was closed.
 */
export class Decoder {
  /** Each bitmap's size, from now on. */
  size: Size = { width: 640, height: 480 }
  /** The bitmaps made, in order. */
  readonly made: FakeBitmap[] = []
  /** How many JPEGs it refused. */
  refused = 0

  constructor() {
    vi.stubGlobal('createImageBitmap', async (source: Blob) => {
      if (source.size === BROKEN.length) {
        this.refused += 1
        throw new DOMException('The source image could not be decoded.', 'InvalidStateError')
      }
      const made = new FakeBitmap(this.size.width, this.size.height)
      this.made.push(made)
      return made
    })
  }
}

type Callback = (entries: unknown[]) => void

/**
 * The page's observers, by hand: whether the live image is on screen, and its box's size, as
 * a test says. Each observer is kept while it observes.
 */
export class Observers {
  readonly #onScreen = new Set<Callback>()
  readonly #sized = new Set<Callback>()

  constructor() {
    const by = (all: Set<Callback>) =>
      class {
        readonly #callback: Callback
        constructor(callback: Callback) {
          this.#callback = callback
        }
        observe(): void {
          all.add(this.#callback)
        }
        unobserve(): void {
          all.delete(this.#callback)
        }
        disconnect(): void {
          all.delete(this.#callback)
        }
      }
    vi.stubGlobal('IntersectionObserver', by(this.#onScreen))
    vi.stubGlobal('ResizeObserver', by(this.#sized))
  }

  /** How many observe now. */
  get observing(): number {
    return this.#onScreen.size + this.#sized.size
  }

  /** The live image scrolled on screen, or off it. */
  onScreen(shown: boolean): void {
    for (const callback of [...this.#onScreen]) callback([{ isIntersecting: shown }])
  }

  /** Its box resized: CSS pixels. */
  resize(width: number, height: number): void {
    for (const callback of [...this.#sized]) callback([{ contentRect: { width, height } }])
  }
}

/** Whether the page is shown, by hand: as a tab put behind another is hidden. */
export class Visibility {
  #hidden = false

  constructor() {
    Object.defineProperty(document, 'visibilityState', {
      configurable: true,
      get: () => (this.#hidden ? 'hidden' : 'visible'),
    })
  }

  /** The page hidden, or shown again, and told so. */
  hide(hidden: boolean): void {
    this.#hidden = hidden
    document.dispatchEvent(new Event('visibilitychange'))
  }

  /** The page's own visibility again. */
  restore(): void {
    Reflect.deleteProperty(document, 'visibilityState')
  }
}

/** The instrument's `preview` Thing as P1.23 serves it, in the parts a live image uses. */
export interface PreviewParts {
  /** Its MJPEG streams. */
  readonly streams?: readonly string[]
  /** Its binary WebSockets. */
  readonly sockets?: readonly string[]
  /** Its events. */
  readonly events?: readonly string[]
}

/** The `preview` Thing: by default both MJPEG streams, no WebSocket, and the capture's event. */
export function previewThing({
  streams = ['lores_mjpeg_stream', 'mjpeg_stream'],
  sockets = [],
  events = ['captured'],
}: PreviewParts = {}): FakeThing {
  return {
    streams,
    binary: Object.fromEntries(sockets.map((socket) => [socket, undefined])),
    events: Object.fromEntries(events.map((event) => [event, {}])),
  }
}

/** The fake service, with its Things' streams, as a live image's test drives it. */
export class LiveService {
  readonly server: FakeServer
  readonly client: Client
  /** Each WebSocket the page opened, in order. */
  readonly sockets: FakeSocket[]
  /** Each MJPEG stream the page asked for, in order, by `thing/stream`. */
  readonly #mjpeg = new Map<string, FakeMjpegStream[]>()
  /** Each stream of events the page opened, in order, by Thing. */
  readonly #events = new Map<string, FakeEventStream[]>()

  constructor(things: Readonly<Record<string, FakeThing>> = { preview: previewThing() }) {
    const descriptions = Object.fromEntries(
      Object.entries(things).map(([name, thing]) => [name, describeThing(name, thing)]),
    )
    this.server = fakeServer({
      'GET /api/v1/things/': () =>
        json(Object.fromEntries(Object.keys(things).map((name) => [name, `${ROOT}${name}/`]))),
      'GET /api/v1/thing_descriptions/': () => json(descriptions),
    })
    for (const [name, thing] of Object.entries(things)) {
      for (const stream of thing.streams ?? []) {
        const key = `${name}/${stream}`
        this.server.routes.set(`GET /api/v1/${key}`, (request) => {
          const answer = this.server.mjpegStream(request)
          this.#mjpeg.set(key, [...this.mjpeg(key), answer])
          return answer.response
        })
      }
      if (Object.keys(thing.events ?? {}).length > 0) {
        this.server.routes.set(`GET /api/v1/${name}/events`, (request) => {
          const answer = this.server.eventStream(request)
          this.#events.set(name, [...(this.#events.get(name) ?? []), answer])
          return answer.response
        })
      }
    }
    const { open, sockets } = fakeSockets()
    this.sockets = sockets
    this.client = new Client({ root: ROOT, fetch: this.server.fetch, openSocket: open })
  }

  /** The MJPEG streams of `key`, `thing/stream`, asked for, in order. */
  mjpeg(key = 'preview/mjpeg_stream'): FakeMjpegStream[] {
    return this.#mjpeg.get(key) ?? []
  }

  /** The MJPEG streams of `key` open now. */
  watched(key = 'preview/mjpeg_stream'): FakeMjpegStream[] {
    return this.mjpeg(key).filter((stream) => stream.open)
  }

  /** The newest MJPEG stream of `key` open now; throws if none is. */
  stream(key = 'preview/mjpeg_stream'): FakeMjpegStream {
    const open = this.watched(key).at(-1)
    if (open === undefined) throw new Error(`no stream of ${key} is open`)
    return open
  }

  /** Whether a stream of `thing`'s events is open. */
  followed(thing = 'preview'): boolean {
    return (this.#events.get(thing) ?? []).some((stream) => stream.open)
  }

  /** Thing `thing` sends event `event`, to each stream of its events open. */
  send(event: string, data: unknown = null, thing = 'preview'): void {
    for (const stream of this.#events.get(thing) ?? []) if (stream.open) stream.send(data, event)
  }

  /** The WebSockets the page has open, or opening: those it hasn't closed and the service
   * hasn't dropped. */
  get openSockets(): FakeSocket[] {
    return this.sockets.filter((socket) => socket.readyState < 2)
  }

  /** What was sent on `socket`, each message read as JSON. */
  static said(socket: FakeSocket): Record<string, unknown>[] {
    return socket.sent.map((text) => JSON.parse(text) as Record<string, unknown>)
  }
}

/** A component mounted with the fake service's client. */
export interface MountedLive {
  /** Its element's root, in the document. */
  readonly root: HTMLElement
  /** Its props, which a test may change. */
  readonly props: Record<string, unknown>
  /** What it emitted, by event: each time, its arguments. */
  readonly emitted: Record<string, unknown[][]>
  /** The first element matching `selector`, in the document; throws if none. */
  find<E extends Element = HTMLElement>(selector: string): E
  /** The elements matching `selector`, in the document. */
  all<E extends Element = HTMLElement>(selector: string): E[]
  /** Takes it out of the page, and stops the connection. */
  unmount(): void
}

/** `component` with `props`, mounted in an app with Pinia and `service`'s client provided. */
export function mountLive(
  service: LiveService,
  component: Component,
  props: Record<string, unknown> = {},
): MountedLive {
  const root = document.createElement('div')
  document.body.append(root)
  const state = reactive({ ...props })
  const emitted: Record<string, unknown[][]> = {}
  const Host = defineComponent(
    () => () =>
      h(component, {
        ...state,
        onDoubleClick: (...args: unknown[]) => (emitted.doubleClick ??= []).push(args),
      }),
  )
  const app = createApp(Host)
  const pinia = createPinia()
  app.use(pinia)
  provideClient(app, service.client)
  setActivePinia(pinia)
  app.mount(root)
  const all = <E extends Element = HTMLElement>(selector: string): E[] => [
    ...document.body.querySelectorAll<E>(selector),
  ]
  return {
    root,
    props: state,
    emitted,
    find<E extends Element = HTMLElement>(selector: string): E {
      const found = all<E>(selector)[0]
      if (found === undefined) throw new Error(`nothing matches \`${selector}\``)
      return found
    },
    all,
    unmount() {
      app.runWithContext(() => useConnectionStore().connection.stop())
      app.unmount()
      root.remove()
    },
  }
}
