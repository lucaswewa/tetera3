/**
 * A fake teta-wot, for the client's tests (ADR-0022), after microscope's fake server: a `fetch`
 * that answers from routes, server-sent event and MJPEG streams that a test writes to, ends or
 * breaks, WebSockets that a test opens and closes, each Thing's own socket, which tells what the
 * client asks of it as a test changes and emits it, and Thing Descriptions written by teta-wot's
 * own rules. The end-to-end tests hold its descriptions and answers to the service's.
 *
 * Given a token, it asks every request for it but the descriptions' and the list of Things', as a
 * service on the lab's network does (ADR-0033), and refuses one without it with teta-wot's 401; and
 * a Thing's socket for it as its first message, closing one that gives anything else with 1008.
 */
import { vi } from 'vitest'
import type { Bytes, Opener, SocketLike } from './client'
import type { InvocationRecord, InvocationStatus } from './invocation'
import type { DataSchema, Form, Link, SecurityScheme, ThingDescription } from './td'
import { POLICY_VIOLATION, type TokenStorage } from './token'

/** The fake service's origin. */
export const ORIGIN = 'http://tetera.test'

/** Its API's prefix, as the service's. */
export const PREFIX = '/api/v1'

/** Its API's root. */
export const ROOT = `${ORIGIN}${PREFIX}/`

/** A request the fake service received. */
export interface Received {
  readonly url: URL
  readonly method: string
  readonly headers: Headers
  /** Its body, if it was text: JSON's. */
  readonly body: string | undefined
  /** Its body, if it was bytes: as they were sent. */
  readonly bytes?: Bytes | undefined
  readonly signal: AbortSignal | undefined
}

/** A route's answer: a function of the request, or a JSON value answered with a 200. */
export type Route =
  ((request: Received) => Response | Promise<Response>) | object | string | number | boolean | null

/** A JSON answer. */
export function json(body: unknown, status = 200): Response {
  return new Response(body === undefined ? null : JSON.stringify(body), {
    status,
    headers: { 'Content-Type': 'application/json' },
  })
}

/** A problem's answer, as teta-wot writes it. */
export function problem(status: number, title: string, detail: string, type?: string): Response {
  return new Response(JSON.stringify({ type: type ?? null, title, status, detail }), {
    status,
    headers: { 'Content-Type': 'application/problem+json' },
  })
}

/**
 * Lets fake time go by, a millisecond at a time, until `done` holds, and returns how long that
 * took. Past `limit` it throws, so that a test says what never came, rather than timing out.
 * For tests on Vitest's fake timers.
 */
export async function timeUntil(done: () => boolean, limit = 60_000): Promise<number> {
  const start = performance.now()
  while (!done()) {
    if (performance.now() - start >= limit) throw new Error(`not within ${limit} ms`)
    await vi.advanceTimersByTimeAsync(1)
  }
  return performance.now() - start
}

/** `answer`, unless `signal` aborts first: then its reason. */
function abortable<T>(answer: T | Promise<T>, signal: AbortSignal | undefined): Promise<T> {
  if (signal === undefined) return Promise.resolve(answer)
  return new Promise<T>((resolve, reject) => {
    const abort = () => reject(signal.reason)
    signal.addEventListener('abort', abort, { once: true })
    Promise.resolve(answer)
      .then(resolve, reject)
      .finally(() => signal.removeEventListener('abort', abort))
  })
}

/** An answer that never comes: the service took the request and went quiet. */
export function never(): Promise<Response> {
  return new Promise<Response>(() => undefined)
}

/** The challenge of teta-wot's 401, when its security is a bearer token. */
export const CHALLENGE = 'Bearer realm="teta-wot"'

/** teta-wot's 401 for a call without the token, or with a wrong one. */
export function notAuthenticated(): Response {
  return new Response(JSON.stringify({ detail: 'Not authenticated' }), {
    status: 401,
    headers: { 'Content-Type': 'application/json', 'WWW-Authenticate': CHALLENGE },
  })
}

/** What anyone may read of a service that asks for its token: its descriptions, as teta-wot's. */
const PUBLIC = [`${PREFIX}/thing_descriptions/`, `${PREFIX}/things/`]

/** A storage of a test's own, as the page's local storage is: what it keeps, by key. */
export function memoryStorage(kept: Record<string, string> = {}): TokenStorage & {
  readonly kept: Map<string, string>
} {
  const map = new Map(Object.entries(kept))
  return {
    kept: map,
    getItem: (key) => map.get(key) ?? null,
    setItem: (key, value) => void map.set(key, value),
    removeItem: (key) => void map.delete(key),
  }
}

/** A stream whose body a test writes, ends or breaks. */
interface Breakable {
  fail(reason?: unknown): void
}

/** The fake service. */
export class FakeServer {
  /** Every request, in order. */
  readonly received: Received[] = []
  /** The routes, by `METHOD /path`. */
  readonly routes = new Map<string, Route>()
  /**
   * The token every request gives but the descriptions' and the list of Things', as a service on
   * the lab's network asks: none by default, as on loopback.
   */
  token: string | undefined
  /** Every Thing's socket the client opened, in order. */
  readonly sockets: FakeThingSocket[] = []
  /** Whether a Thing's socket waits for the test to accept it, rather than opening at once. */
  holdSockets = false
  readonly #streams = new Set<Breakable>()
  #down = false

  constructor(routes: Record<string, Route> = {}) {
    for (const [key, route] of Object.entries(routes)) this.routes.set(key, route)
  }

  /**
   * What opens a Thing's own socket, `{thing}/ws`, on it: accepted as soon as the client is
   * listening, unless the service is down, when it fails, or `holdSockets` holds it.
   */
  readonly openSocket: Opener = (url) => {
    const socket = new FakeThingSocket(url, this)
    this.sockets.push(socket)
    queueMicrotask(() => {
      if (socket.readyState !== 0) return
      if (this.#down) socket.drop()
      else if (!this.holdSockets) socket.open()
    })
    return socket
  }

  /** The Things' sockets open now: `thing`'s alone, if named. */
  openSockets(thing?: string): FakeThingSocket[] {
    return this.sockets.filter(
      (socket) => socket.readyState === 1 && (thing === undefined || socket.thing === thing),
    )
  }

  /** `thing`'s property `property` changed to `value`: told to each of its sockets observing it. */
  change(thing: string, property: string, value: unknown): void {
    for (const socket of this.openSockets(thing)) {
      if (socket.observed.has(property)) {
        socket.message(
          JSON.stringify({ messageType: 'propertyStatus', data: { [property]: value } }),
        )
      }
    }
  }

  /** `thing`'s event `event` happened, with `data`: told to each of its sockets subscribed to it. */
  emit(thing: string, event: string, data: unknown = null): void {
    const timestamp = new Date().toISOString()
    for (const socket of this.openSockets(thing)) {
      if (socket.subscribed.has(event)) {
        socket.message(
          JSON.stringify({ messageType: 'event', data: { [event]: { data, timestamp } } }),
        )
      }
    }
  }

  /** The `fetch` that asks it. */
  readonly fetch: typeof globalThis.fetch = async (input, init = {}) => {
    const sent = init.body ?? undefined
    const request: Received = {
      url: new URL(String(input instanceof Request ? input.url : input)),
      method: init.method ?? 'GET',
      headers: new Headers(init.headers),
      body: typeof sent === 'string' ? sent : undefined,
      bytes:
        sent instanceof Blob || sent instanceof ArrayBuffer || ArrayBuffer.isView(sent)
          ? sent
          : undefined,
      signal: init.signal ?? undefined,
    }
    this.received.push(request)
    request.signal?.throwIfAborted()
    if (this.#down) throw new TypeError('Failed to fetch')
    if (!this.takes(request)) return notAuthenticated()
    const route = this.routes.get(`${request.method} ${request.url.pathname}`)
    if (route === undefined) return json({ detail: 'Not Found' }, 404)
    // As the page's fetch does, it gives up when its signal aborts, answered or not.
    const answer =
      typeof route === 'function' ? await abortable(route(request), request.signal) : json(route)
    request.signal?.throwIfAborted()
    return answer
  }

  /**
   * Whether it takes `request`: always without a token, and with one, a request for what anyone
   * may read, or one that gives the token, as teta-wot reads `Authorization`.
   */
  takes(request: Pick<Received, 'url' | 'headers'>): boolean {
    if (this.token === undefined || PUBLIC.includes(request.url.pathname)) return true
    const [scheme, given] = (request.headers.get('Authorization') ?? '').trim().split(/\s+/, 2)
    return scheme?.toLowerCase() === 'bearer' && given === this.token
  }

  /**
   * Asks every caller for `token` from now on, as a service on the lab's network does, and says so
   * in each Thing's description, as teta-wot does: a test's service of any feature, guarded.
   */
  askForToken(token: string): void {
    this.token = token
    const key = `GET ${PREFIX}/thing_descriptions/`
    const described = this.routes.get(key)
    if (described === undefined) return
    this.routes.set(key, async (request: Received) => {
      const answer = typeof described === 'function' ? await described(request) : json(described)
      const all = (await answer.json()) as Record<string, ThingDescription>
      const guarded = Object.entries(all).map(([name, td]) => [name, { ...td, ...BEARER }])
      return json(Object.fromEntries(guarded))
    })
  }

  /** Whether it is down: then no request has an answer. */
  get down(): boolean {
    return this.#down
  }

  /** Stops it, as a service that exits does: its streams and sockets break, and nothing answers. */
  kill(): void {
    this.#down = true
    for (const stream of [...this.#streams]) stream.fail(new TypeError('network error'))
    for (const socket of this.sockets) if (socket.readyState <= 1) socket.drop()
  }

  /** Starts it again. */
  revive(): void {
    this.#down = false
  }

  /** The requests for `key`, `METHOD /path`. */
  requests(key: string): Received[] {
    return this.received.filter((r) => `${r.method} ${r.url.pathname}` === key)
  }

  /** A stream of server-sent events in answer to `request`, which a test writes to. */
  eventStream(request: Received): FakeEventStream {
    return new FakeEventStream(request, this.#streams)
  }

  /** An MJPEG stream in answer to `request`, which a test writes frames to. */
  mjpegStream(request: Received, boundary = 'frame'): FakeMjpegStream {
    return new FakeMjpegStream(request, this.#streams, boundary)
  }
}

/** A fake service answering from `routes`. */
export function fakeServer(routes: Record<string, Route> = {}): FakeServer {
  return new FakeServer(routes)
}

const encoder = new TextEncoder()

/** A body a test writes, ends or breaks; broken too when its request is aborted. */
class Body implements Breakable {
  readonly stream: ReadableStream<Uint8Array>
  #controller!: ReadableStreamDefaultController<Uint8Array>
  #open = true
  readonly #all: Set<Breakable>

  constructor(request: Received, all: Set<Breakable>) {
    this.#all = all
    this.stream = new ReadableStream<Uint8Array>({
      start: (controller) => {
        this.#controller = controller
      },
      cancel: () => this.#finish(),
    })
    all.add(this)
    request.signal?.addEventListener('abort', () => this.fail(request.signal?.reason), {
      once: true,
    })
  }

  /** Whether it is still open. */
  get open(): boolean {
    return this.#open
  }

  write(bytes: Uint8Array): void {
    if (this.#open) this.#controller.enqueue(bytes)
  }

  /** Ends it, as a service that closes the stream does. */
  end(): void {
    if (!this.#open) return
    this.#finish()
    this.#controller.close()
  }

  /** Breaks it, as a connection that drops does. */
  fail(reason: unknown = new TypeError('network error')): void {
    if (!this.#open) return
    this.#finish()
    this.#controller.error(reason)
  }

  #finish(): void {
    this.#open = false
    this.#all.delete(this)
  }
}

/** A stream of server-sent events. */
export class FakeEventStream {
  readonly response: Response
  readonly #body: Body

  constructor(request: Received, all: Set<Breakable>) {
    this.#body = new Body(request, all)
    this.response = new Response(this.#body.stream, {
      headers: { 'Content-Type': 'text/event-stream' },
    })
  }

  /** Whether it is still open. */
  get open(): boolean {
    return this.#body.open
  }

  /** Writes `text` as it is. */
  raw(text: string): void {
    this.#body.write(encoder.encode(text))
  }

  /** Writes an event: its data as JSON, named `event` if given, as teta-wot's Things' streams. */
  send(data: unknown, event?: string, id?: string): void {
    const lines = [
      ...(event === undefined ? [] : [`event: ${event}`]),
      `data: ${JSON.stringify(data)}`,
      ...(id === undefined ? [] : [`id: ${id}`]),
    ]
    this.raw(`${lines.join('\n')}\n\n`)
  }

  /** Writes a keep-alive comment. */
  keepAlive(): void {
    this.raw(':\n\n')
  }

  end(): void {
    this.#body.end()
  }

  fail(reason?: unknown): void {
    this.#body.fail(reason)
  }
}

/** A small JPEG: start of image, `n`, a stuffed 0xFF, then end of image. */
export function jpeg(n: number): Uint8Array<ArrayBuffer> {
  return Uint8Array.of(0xff, 0xd8, n, 0xff, 0x00, n, 0xff, 0xd9)
}

/** One part of an MJPEG stream, as teta-wot writes it. */
export function mjpegPart(frame: Uint8Array, boundary = 'frame'): Uint8Array<ArrayBuffer> {
  const head = encoder.encode(`--${boundary}\r\nContent-Type: image/jpeg\r\n\r\n`)
  const part = new Uint8Array(head.length + frame.length + 2)
  part.set(head)
  part.set(frame, head.length)
  part.set([13, 10], head.length + frame.length)
  return part
}

/** An MJPEG stream. */
export class FakeMjpegStream {
  readonly response: Response
  readonly #body: Body
  readonly #boundary: string

  constructor(request: Received, all: Set<Breakable>, boundary: string) {
    this.#body = new Body(request, all)
    this.#boundary = boundary
    this.response = new Response(this.#body.stream, {
      headers: { 'Content-Type': `multipart/x-mixed-replace; boundary=${boundary}` },
    })
  }

  /** Whether it is still open. */
  get open(): boolean {
    return this.#body.open
  }

  /** Writes a frame. */
  push(frame: Uint8Array): void {
    this.#body.write(mjpegPart(frame, this.#boundary))
  }

  /** Writes bytes as they are. */
  write(bytes: Uint8Array): void {
    this.#body.write(bytes)
  }

  end(): void {
    this.#body.end()
  }

  fail(reason?: unknown): void {
    this.#body.fail(reason)
  }
}

/** A fake WebSocket, which a test opens, writes to and closes. */
export class FakeSocket implements SocketLike {
  readonly url: string
  binaryType: BinaryType = 'blob'
  readyState = 0
  onopen: ((event: Event) => void) | null = null
  onmessage: ((message: MessageEvent) => void) | null = null
  onclose: ((event: CloseEvent) => void) | null = null
  onerror: ((event: Event) => void) | null = null
  /** What the client sent. */
  readonly sent: string[] = []
  /** How the client closed it, if it did. */
  closed: { code: number | undefined; reason: string | undefined } | undefined

  constructor(url: string) {
    this.url = url
  }

  send(data: string): void {
    if (this.readyState !== 1) throw new Error('the socket is not open')
    this.sent.push(data)
  }

  close(code?: number, reason?: string): void {
    this.closed = { code, reason }
    this.readyState = 3
  }

  /** The service accepts it. */
  open(): void {
    this.readyState = 1
    this.onopen?.({ type: 'open' } as Event)
  }

  /** The service sends `data`. */
  message(data: ArrayBuffer | string): void {
    this.onmessage?.({ data } as MessageEvent)
  }

  /** The service, or the network, closes it. */
  drop(code = 1006): void {
    this.readyState = 3
    this.onerror?.({ type: 'error' } as Event)
    this.onclose?.({ code } as CloseEvent)
  }
}

/** What a Thing's socket on the fake service is asked: teta-wot's messages, as JSON. */
interface Asked {
  readonly messageType?: unknown
  readonly data?: unknown
  readonly authorization?: unknown
}

/** `text` read as a JSON object, or nothing. */
function asked(text: string): Asked | undefined {
  try {
    const read: unknown = JSON.parse(text)
    return typeof read === 'object' && read !== null ? (read as Asked) : undefined
  } catch {
    return undefined
  }
}

/**
 * A Thing's own socket on the fake service, `{thing}/ws`, as teta-wot serves it: it hears the
 * token first where the service asks for one, closing with 1008 a socket that gives anything else,
 * then each `addPropertyObservation` and `addEventSubscription`, and is told what it asked for.
 * What it answers comes after what the client sent, as a service's does.
 */
export class FakeThingSocket extends FakeSocket {
  /** The Thing whose socket it is. */
  readonly thing: string
  /** The properties it was asked to observe. */
  readonly observed = new Set<string>()
  /** The events it was asked to subscribe to. */
  readonly subscribed = new Set<string>()
  readonly #server: FakeServer
  #authenticated = false

  constructor(url: string, server: FakeServer) {
    super(url)
    this.#server = server
    const path = new URL(url).pathname
    this.thing =
      path
        .replace(/\/ws\/?$/, '')
        .split('/')
        .at(-1) ?? ''
  }

  /** Whether the client gave the token, where the service asks for it: until then, it is deaf. */
  get authenticated(): boolean {
    return this.#authenticated || this.#server.token === undefined
  }

  /** The messages the client sent, read as JSON. */
  get messages(): Asked[] {
    return this.sent.map((text) => asked(text) ?? {})
  }

  override send(data: string): void {
    super.send(data)
    const told = asked(data)
    if (!this.authenticated) {
      if (told?.authorization === `Bearer ${this.#server.token}`) this.#authenticated = true
      else queueMicrotask(() => this.readyState === 1 && this.drop(POLICY_VIOLATION))
      return
    }
    const names = typeof told?.data === 'object' && told.data !== null ? Object.keys(told.data) : []
    if (told?.messageType === 'addPropertyObservation') {
      for (const name of names) this.observed.add(name)
    } else if (told?.messageType === 'addEventSubscription') {
      for (const name of names) this.subscribed.add(name)
    }
  }

  /**
   * Refuses `name`, as teta-wot answers one its Thing lacks, 404, or a property it can't observe,
   * 403: `kind` says which the client asked for.
   */
  refuse(kind: 'property' | 'event', name: string, status: 404 | 403 = 404): void {
    this.observed.delete(name)
    this.subscribed.delete(name)
    this.message(
      JSON.stringify({
        messageType: 'response',
        operation: kind === 'property' ? 'observeproperty' : 'subscribeevent',
        name,
        error: {
          status: String(status),
          type: `https://w3c.github.io/web-thing-protocol/errors#${status === 404 ? 'not-found' : 'not-observable'}`,
          title: status === 404 ? 'Not Found' : 'Not Observable',
          detail:
            status === 404
              ? `No ${kind} found with the name '${name}'.`
              : `Property '${name}' is not observable.`,
        },
      }),
    )
  }
}

/** Fake WebSockets: what opens them, and each one opened. */
export function fakeSockets(): { open: Opener; sockets: FakeSocket[] } {
  const sockets: FakeSocket[] = []
  return {
    sockets,
    open: (url) => {
      const socket = new FakeSocket(url)
      sockets.push(socket)
      return socket
    },
  }
}

/** A Thing for `describeThing`: its affordances, as a Thing's code declares them. */
export interface FakeThing {
  readonly title?: string
  readonly properties?: Readonly<
    Record<string, DataSchema & { readonly observable?: boolean; readonly readOnly?: boolean }>
  >
  readonly actions?: Readonly<
    Record<string, { readonly input?: DataSchema; readonly output?: DataSchema }>
  >
  readonly events?: Readonly<Record<string, { readonly data?: DataSchema }>>
  /** Its MJPEG streams' names. */
  readonly streams?: readonly string[]
  /** Its binary streams' names, and their parameters' schemas. */
  readonly binary?: Readonly<Record<string, DataSchema | undefined>>
}

/** The security a description says every interaction needs, as teta-wot writes it: a token's. */
export const BEARER: { security: string; securityDefinitions: Record<string, SecurityScheme> } = {
  security: 'bearer_sc',
  securityDefinitions: {
    bearer_sc: {
      scheme: 'bearer',
      description: 'A bearer token (RFC 6750)',
      in: 'header',
      name: 'Authorization',
      format: 'opaque',
    },
  },
}

/** The security a description says every interaction needs, as teta-wot writes it: none. */
export const NO_SECURITY: {
  security: string
  securityDefinitions: Record<string, SecurityScheme>
} = {
  security: 'no_security',
  securityDefinitions: { no_security: { scheme: 'nosec', description: 'No security' } },
}

/** How `describeThing` writes a description. */
export interface Described {
  /** Where its WebSocket's URL and its `base` are: the host the service was asked under. */
  readonly origin?: string | undefined
  /** Its forms' paths' prefix: the service's API's. */
  readonly prefix?: string | undefined
  /** What every interaction needs: `token`, the service's token, or `none`. */
  readonly security?: 'token' | 'none' | undefined
  /**
   * Whether it gives the Thing's own socket, `{thing}/ws`, as teta-wot does, for each observable
   * property and each event. Not by default: the streams of events alone, as the app's test
   * services serve them, and as the client follows a Thing that gives no socket.
   */
  readonly socket?: boolean | undefined
}

/**
 * Thing `name`'s description, as teta-wot's HTTP binding writes it in its default profile: its
 * forms' paths under `prefix`, its WebSocket's URL, if it gives it, and its `base` from `origin`;
 * and with `security`, what every interaction needs.
 */
export function describeThing(
  name: string,
  thing: FakeThing,
  { origin = ORIGIN, prefix = PREFIX, security, socket = false }: Described = {},
): ThingDescription {
  const path = `${prefix}/${name}/`
  const websocket = `${origin.replace(/^http/, 'ws')}${path}ws`
  const invocations = `${prefix}/action_invocations/`
  const sorted = <T>(record: Readonly<Record<string, T>> = {}) =>
    Object.entries(record).sort(([a], [b]) => (a < b ? -1 : 1))
  const properties = Object.fromEntries(
    sorted(thing.properties).map(([property, { observable, readOnly, ...schema }]) => {
      const href = `${path}${property}`
      const forms: Form[] = [
        { href, op: readOnly === true ? ['readproperty'] : ['readproperty', 'writeproperty'] },
      ]
      if (observable === true) {
        forms.push({ href, op: ['observeproperty', 'unobserveproperty'], subprotocol: 'sse' })
        if (socket) forms.push({ href: websocket, op: ['observeproperty'] })
      }
      return [
        property,
        {
          ...schema,
          title: property,
          readOnly: readOnly === true,
          ...(observable === true ? { observable: true } : {}),
          forms,
        },
      ]
    }),
  )
  const actions = Object.fromEntries(
    sorted(thing.actions).map(([action, { input, output }]) => [
      action,
      {
        title: action,
        input: { ...(input ?? { type: 'null' as const }), title: `${action}_input` },
        output: { ...(output ?? { type: 'null' as const }), title: `${action}_output` },
        synchronous: false,
        uriVariables: { id: { type: 'string' as const, title: 'Invocation ID', format: 'uuid' } },
        forms: [
          { href: `${path}${action}`, op: ['invokeaction'] },
          { href: `${invocations}{id}`, op: ['queryaction', 'cancelaction'] },
        ],
      },
    ]),
  )
  const events = Object.fromEntries(
    sorted(thing.events).map(([event, { data }]) => [
      event,
      {
        title: event,
        ...(data === undefined ? {} : { data }),
        forms: [
          {
            href: `${path}${event}`,
            op: ['subscribeevent', 'unsubscribeevent'],
            subprotocol: 'sse',
          },
          ...(socket ? [{ href: websocket, op: ['subscribeevent'] }] : []),
        ],
      },
    ]),
  )
  const links: Link[] = []
  for (const stream of thing.streams ?? []) {
    links.push(
      { href: `${path}${stream}`, rel: 'alternate', type: 'multipart/x-mixed-replace' },
      { href: `${path}${stream}/viewer`, rel: 'alternate', type: 'text/html' },
    )
  }
  for (const [stream, parameters] of Object.entries(thing.binary ?? {})) {
    links.push({
      href: `${path}${stream}`,
      rel: 'alternate',
      type: 'application/octet-stream',
      subprotocol: 'websocket',
      ...(parameters === undefined ? {} : { parameters }),
    })
  }
  const all = Object.values(thing.properties ?? {})
  const forms: Form[] = []
  const ops = [
    ...(all.length > 0 ? ['readallproperties'] : []),
    ...(all.some((p) => p.readOnly !== true) ? ['writemultipleproperties'] : []),
  ]
  if (ops.length > 0) forms.push({ href: `${path}properties`, op: ops })
  if (all.some((p) => p.observable === true)) {
    forms.push({
      href: `${path}properties`,
      op: ['observeallproperties', 'unobserveallproperties'],
      subprotocol: 'sse',
    })
  }
  if (Object.keys(thing.actions ?? {}).length > 0) {
    forms.push({ href: `${path}actions`, op: ['queryallactions'] })
  }
  if (Object.keys(thing.events ?? {}).length > 0) {
    forms.push({
      href: `${path}events`,
      op: ['subscribeallevents', 'unsubscribeallevents'],
      subprotocol: 'sse',
    })
  }
  return {
    title: thing.title ?? name,
    base: `${origin}/`,
    ...(security === 'token' ? BEARER : security === 'none' ? NO_SECURITY : {}),
    ...(Object.keys(properties).length > 0 ? { properties } : {}),
    ...(Object.keys(actions).length > 0 ? { actions } : {}),
    ...(Object.keys(events).length > 0 ? { events } : {}),
    ...(links.length > 0 ? { links } : {}),
    ...(forms.length > 0 ? { forms } : {}),
  }
}

/** An invocation's record, as teta-wot writes it. */
export function invocationRecord(
  id: string,
  status: InvocationStatus,
  parts: Partial<InvocationRecord> & { thing?: string; actionName?: string } = {},
): InvocationRecord {
  const { thing = 'stage', actionName = 'move', ...rest } = parts
  const href = `${ORIGIN}${PREFIX}/action_invocations/${id}`
  return {
    status,
    id,
    action: `${PREFIX}/${thing}/${actionName}`,
    href,
    timeRequested: '2026-12-22T10:00:00.000',
    timeStarted: status === 'pending' ? null : '2026-12-22T10:00:00.010',
    timeCompleted: ['completed', 'error', 'cancelled'].includes(status)
      ? '2026-12-22T10:00:01.000'
      : null,
    links: [
      { rel: 'self', href },
      { rel: 'output', href: `${href}/output` },
    ],
    input: null,
    output: null,
    log: [],
    error: null,
    ...rest,
  }
}
