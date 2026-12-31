/**
 * The client of the service's API (ADR-0022), after microscope's WoT client (its ADR-0014) and
 * Tetera's typed client (its ADR-0039). It sends JSON, or bytes as they are, through `fetch`, with
 * a time limit on each call merged with its caller's abort; follows server-sent events and MJPEG
 * streams through `fetch` too, so that one header hook covers every request; follows a Thing's
 * changes and events over the Thing's own WebSocket, where its description gives one, as a socket
 * holds none of the six connections a browser makes to the service (`socket.ts`); and fails one
 * way, as an `ApiError`.
 *
 * On the lab's network it gives the service's token (ADR-0033, `token.ts`) on every call, stream
 * and socket. A call or a stream the service refuses with 401 waits for the token to be given, and
 * is tried again with it; and so does a socket it closes with 1008.
 *
 * Its URLs are the Things' descriptions' (`td.ts`), resolved against its root, `/api/v1/` on
 * the page's own origin. Only the entry points are written here: `thing_descriptions/` and
 * `things/`, and teta-wot's list of invocations, which checks a token.
 */
import { markRaw } from 'vue'
import { ApiError, fromResponse, unanswered } from './errors'
import { parseMultipart, multipartBoundary } from './mjpeg'
import { FIRST_RETRY, LONGEST_RETRY, STEADY } from './retry'
import { ThingSocket, type Followed, type SocketHost, type SocketListener } from './socket'
import { byteChunks, parseEventStream, textChunks, type SseMessage } from './sse'
import type { ThingDescription } from './td'
import { Token, tokenOf } from './token'

/** Where the API is, on the service's origin (ADR-0015, ADR-0021). */
export const API_ROOT = '/api/v1/'

/** How long a call waits for its answer, unless told, ms. */
export const TIME_LIMIT = 10_000

export { FIRST_RETRY, LONGEST_RETRY, STEADY }

/** What opens a WebSocket: the browser's own, or a test's fake. */
export type Opener = (url: string) => SocketLike

/** What the client needs of a WebSocket. */
export interface SocketLike {
  binaryType: BinaryType
  readonly readyState: number
  onopen: ((event: Event) => void) | null
  onmessage: ((message: MessageEvent) => void) | null
  onclose: ((event: CloseEvent) => void) | null
  onerror: ((event: Event) => void) | null
  send(data: string): void
  close(code?: number, reason?: string): void
}

/** How a client is made. Each part has a default for the page. */
export interface ClientOptions {
  /** The API's root: by default `/api/v1/` on the page's origin. */
  root?: string | URL | undefined
  /** The `fetch` to call: by default the page's. */
  fetch?: typeof globalThis.fetch | undefined
  /** Headers for every request, beside the token's. */
  headers?: (() => Record<string, string>) | undefined
  /** The service's token (ADR-0033): by default, one kept in the page's local storage. */
  token?: Token | undefined
  /** How long each call waits for its answer, unless told, ms. */
  timeLimit?: number | undefined
  /** Opens a WebSocket: by default the page's. */
  openSocket?: Opener | undefined
}

/** A call's limits: its caller's abort, and its time, ms: `Infinity` for none. */
export interface RequestOptions {
  signal?: AbortSignal | undefined
  timeLimit?: number | undefined
}

/** Bytes sent as they are: a file, a blob, or a buffer. */
export type Bytes = Blob | BufferSource

/**
 * A request: its method; its body, sent as JSON whatever its value, or bytes as they are; and
 * its limits.
 */
export interface RequestInit_ extends RequestOptions {
  method?: string | undefined
  /** The body, sent as JSON: `false`, `0` and `null` too. Left out, there is none. */
  body?: unknown
  /** A body of bytes, sent as they are, in `body`'s place: a file's, as an upload's. */
  bytes?: Bytes | undefined
  /** The media type of `bytes`: a blob's own, unless told, else `application/octet-stream`. */
  contentType?: string | undefined
  /** The media type asked for: JSON unless told. */
  accept?: string | undefined
}

/** The media type of bytes that say none. */
export const OCTET_STREAM = 'application/octet-stream'

/** A request's body, and its media type: JSON, bytes, or none. */
function bodyOf(init: RequestInit_): { data: BodyInit; type: string } | undefined {
  const json = 'body' in init && init.body !== undefined
  if (init.bytes !== undefined) {
    if (json) throw new TypeError('a request has one body: JSON or bytes, not both')
    const own = init.bytes instanceof Blob ? init.bytes.type : ''
    return { data: init.bytes, type: init.contentType ?? (own === '' ? OCTET_STREAM : own) }
  }
  return json ? { data: JSON.stringify(init.body), type: 'application/json' } : undefined
}

/**
 * Where a token is checked as the sign-in gives it: teta-wot's list of every invocation, which
 * each of its services serves and asks the token of, and which changes nothing (ADR-0033).
 */
export const TOKEN_CHECK = 'action_invocations'

/** What a token given to `signIn` came to: taken and kept, or refused by the service. */
export type SignedIn = 'taken' | 'refused'

/** Lets an answer's body go unread, so that its connection is free at once. */
async function drop(response: Response): Promise<void> {
  await response.body?.cancel().catch(() => undefined)
}

/** How a stream is followed. */
export interface StreamOptions {
  /** Stops it, as the returned function does. */
  signal?: AbortSignal | undefined
  /** The stream is open: its answer has come. teta-wot sends no first value. */
  onOpen?: (() => void) | undefined
  /** The stream failed or broke: it is followed again after a wait, unless `onEnd` follows. */
  onError?: ((error: ApiError) => void) | undefined
  /** The stream won't be followed again: the server refused it, as with a 404. */
  onEnd?: ((error: ApiError) => void) | undefined
}

/**
 * A signal that aborts at the caller's abort or at the time limit, whichever comes first: at the
 * caller's alone for a limit that isn't finite.
 */
function limited({ signal, timeLimit = TIME_LIMIT }: RequestOptions) {
  const controller = new AbortController()
  let late = false
  const timer = Number.isFinite(timeLimit)
    ? setTimeout(() => {
        late = true
        controller.abort(new DOMException(`no answer within ${timeLimit} ms`, 'TimeoutError'))
      }, timeLimit)
    : undefined
  const forward = () => controller.abort(signal?.reason)
  if (signal?.aborted === true) forward()
  else signal?.addEventListener('abort', forward, { once: true })
  return {
    signal: controller.signal,
    /** Why a call had no answer. */
    why: (): 'aborted' | 'timeout' | 'network' =>
      signal?.aborted === true ? 'aborted' : late ? 'timeout' : 'network',
    /** The limit no longer applies: the answer has come, or the call ended. */
    done: () => {
      clearTimeout(timer)
      signal?.removeEventListener('abort', forward)
    },
  }
}

/** How long a shared stream that no one follows any more stays open, ms: a page that comes
 * straight back, as one does when a route changes, finds it open. */
export const LINGER = 1_000

/** A follower of a shared stream of server-sent events. Each part is optional. */
export interface StreamListener {
  /** An event. */
  message?(message: SseMessage): void
  /** The stream is open: at once if it was already when the follower joined. */
  opened?(): void
  /**
   * The stream broke, or couldn't be opened: it is followed again after a wait, or, when the
   * service wants the token, once it is given.
   */
  broke?(error: ApiError): void
  /** The stream won't be followed again: the server refused it. */
  ended?(error: ApiError): void
}

/** One shared stream, and its followers. */
interface Shared {
  readonly listeners: Set<StreamListener>
  readonly stop: () => void
  open: boolean
  closing: ReturnType<typeof setTimeout> | undefined
}

/** One Thing's socket, shared by its followers, and its closing once none is left. */
interface SharedSocket {
  readonly socket: ThingSocket
  closing: ReturnType<typeof setTimeout> | undefined
}

/**
 * The name `header`, a `Content-Disposition`, gives a file: RFC 6266's `filename*`, in UTF-8, or
 * its `filename`. Undefined if it gives none.
 */
export function filenameOf(header: string | null | undefined): string | undefined {
  if (header === null || header === undefined) return undefined
  const extended = /\bfilename\*\s*=\s*[^']*'[^']*'([^;]+)/i.exec(header)?.[1]
  if (extended !== undefined) {
    try {
      return decodeURIComponent(extended.trim())
    } catch {
      // Not percent-encoded as it should be: the plain name, if there is one.
    }
  }
  const plain = /\bfilename\s*=\s*("(?:[^"\\]|\\.)*"|[^;]*)/i.exec(header)?.[1]?.trim()
  if (plain === undefined || plain === '') return undefined
  return plain.startsWith('"') ? plain.slice(1, -1).replace(/\\(.)/g, '$1') : plain
}

/** The last part of `url`'s path, decoded if it can be, as the browser names a file by it. */
function lastPart(url: URL): string {
  const last = url.pathname.split('/').at(-1) ?? ''
  try {
    return decodeURIComponent(last)
  } catch {
    return last
  }
}

/** The client of one service. */
export class Client {
  /** The API's root, such as `http://127.0.0.1:5000/api/v1/`. */
  readonly root: URL
  /** Opens a WebSocket, for the binary streams. */
  readonly openSocket: Opener
  /** The service's token, kept for the browser, and asked for when it is wanted (ADR-0033). */
  readonly token: Token
  readonly #fetch: typeof globalThis.fetch
  readonly #headers: () => Record<string, string>
  readonly #timeLimit: number
  readonly #troubled = new Set<(error: ApiError) => void>()
  readonly #waking = new Set<() => void>()
  readonly #shared = new Map<string, Shared>()
  readonly #sockets = new Map<string, SharedSocket>()
  readonly #socketHost: SocketHost
  #open = 0

  constructor(options: ClientOptions = {}) {
    this.root = new URL(options.root ?? API_ROOT, globalThis.location?.href)
    // Called as a function, not a method: the page's own fetch refuses any other `this`.
    const fetch = options.fetch ?? ((input, init) => globalThis.fetch(input, init))
    this.#fetch = fetch
    this.#headers = options.headers ?? (() => ({}))
    this.token = options.token ?? new Token()
    this.#timeLimit = options.timeLimit ?? TIME_LIMIT
    this.openSocket = options.openSocket ?? ((url) => new WebSocket(url))
    this.#socketHost = {
      openSocket: (url) => this.openSocket(url),
      token: this.token,
      pause: (ms, signal) => this.pause(ms, signal),
      trouble: (error) => this.#trouble(error),
    }
    // Never made reactive: a proxy can't reach its private fields.
    markRaw(this)
  }

  /** The headers of every request: the hook's, and the token's, `sent`, if there is one. */
  #headersWith(sent: string | undefined): Record<string, string> {
    const authorization = this.token.header(sent)
    return {
      ...this.#headers(),
      ...(authorization === undefined ? {} : { Authorization: authorization }),
    }
  }

  /** `path` resolved against the API's root: `things/` is `/api/v1/things/`. */
  url(path: string): URL {
    return new URL(path, this.root)
  }

  /** How many streams are open: each holds one of the browser's six connections to the service. */
  get openStreams(): number {
    return this.#open
  }

  /** How many Things' sockets are open: they hold none of the browser's six connections. */
  get openSockets(): number {
    let open = 0
    for (const { socket } of this.#sockets.values()) if (socket.open) open += 1
    return open
  }

  /**
   * Every Thing's description, by its name. Anyone may read them, and they say whether the
   * service asks for its token: the token reads that from them.
   */
  async descriptions(options: RequestOptions = {}): Promise<Record<string, ThingDescription>> {
    const read = (await this.request(this.url('thing_descriptions/'), options)) as Record<
      string,
      ThingDescription
    >
    this.token.describe(read)
    return read
  }

  /** Every Thing's name, and its description's URL: what the connection's heartbeat reads. */
  async things(options: RequestOptions = {}): Promise<Record<string, string>> {
    return (await this.request(this.url('things/'), options)) as Record<string, string>
  }

  /**
   * Sends a request and returns its answer: JSON read, text if it isn't JSON, and null for
   * none. Any failure is an `ApiError`.
   */
  async request(url: URL, init: RequestInit_ = {}): Promise<unknown> {
    return this.call(url, init, async (response) => {
      const text = await response.text()
      if (text === '') return null
      const type = response.headers.get('Content-Type') ?? ''
      if (!/[/+]json\b/i.test(type)) return text
      try {
        return JSON.parse(text) as unknown
      } catch (e) {
        throw new ApiError('server', `the answer from ${url.pathname} isn't JSON`, {
          status: response.status,
          cause: e,
        })
      }
    })
  }

  /**
   * Downloads `url`, such as a capture's archive, as a file held whole in the browser: named as
   * the service names it in its `Content-Disposition`, or by the URL's last part, as the browser
   * names what it downloads itself.
   */
  async download(url: URL, options: RequestOptions = {}): Promise<File> {
    return this.call(url, { ...options, accept: '*/*' }, async (response) => {
      const blob = await response.blob()
      const name = filenameOf(response.headers.get('Content-Disposition')) ?? lastPart(url)
      return new File([blob], name, { type: blob.type })
    })
  }

  /**
   * Sends a request, and reads its answer with `read`, within the call's limits. One the service
   * refuses with 401 waits for the token to be given, however long, and is sent again with it; the
   * caller's abort ends the wait. The time limit is each sending's.
   */
  async call<T>(
    url: URL,
    init: RequestInit_,
    read: (response: Response) => Promise<T>,
  ): Promise<T> {
    for (;;) {
      const sent = this.token.current
      try {
        return await this.#send(url, init, read, sent)
      } catch (e) {
        if (!(e instanceof ApiError) || e.kind !== 'unauthenticated') throw e
        try {
          await this.token.refused(sent, init.signal)
        } catch (reason) {
          throw unanswered('aborted', reason)
        }
      }
    }
  }

  /** Sends a request once, with the token `sent`, and reads its answer within the call's limits. */
  async #send<T>(
    url: URL,
    init: RequestInit_,
    read: (response: Response) => Promise<T>,
    sent: string | undefined,
  ): Promise<T> {
    const body = bodyOf(init)
    const limit = limited({ signal: init.signal, timeLimit: init.timeLimit ?? this.#timeLimit })
    const headers: Record<string, string> = {
      Accept: init.accept ?? 'application/json',
      ...this.#headersWith(sent),
    }
    if (body !== undefined) headers['Content-Type'] = body.type
    try {
      const response = await this.#fetch(url, {
        method: init.method ?? 'GET',
        headers,
        body: body?.data,
        signal: limit.signal,
      })
      if (!response.ok) throw await fromResponse(response)
      return await read(response)
    } catch (e) {
      const error = e instanceof ApiError && !limit.signal.aborted ? e : unanswered(limit.why(), e)
      if (error.transient) this.#trouble(error)
      throw error
    } finally {
      limit.done()
    }
  }

  /**
   * Signs the browser in with `given`, the service's token, as its sign-in's dialog gives it:
   * checked by a call that needs it, and kept if the service takes it, when what waits for it is
   * sent again with it. `refused` when the service refuses it; an `ApiError` when it can't say.
   */
  async signIn(given: string, options: RequestOptions = {}): Promise<SignedIn> {
    const token = tokenOf(given)
    if (token === '') return 'refused'
    try {
      // The answer is let go unread: only whether there is one matters.
      await this.#send(this.url(TOKEN_CHECK), options, (r) => drop(r), token)
    } catch (e) {
      if (!(e instanceof ApiError)) throw e
      if (e.kind === 'unauthenticated') return 'refused'
      // No answer, or the service's fault: whether it takes the token is unknown. Any other
      // answer of 4xx is the check's, given once the token was taken.
      if (e.status === undefined || e.status >= 500) throw e
    }
    this.token.give(token)
    return 'taken'
  }

  /**
   * Tells `listener` of each call that had no answer, or an answer of 5xx, and of each stream or
   * socket that broke: the connection checks the service at once. Returns the function that stops.
   */
  onTrouble(listener: (error: ApiError) => void): () => void {
    this.#troubled.add(listener)
    return () => this.#troubled.delete(listener)
  }

  #trouble(error: ApiError): void {
    for (const listener of [...this.#troubled]) listener(error)
  }

  /**
   * Cuts short each wait before what broke is followed again, a stream's or a socket's: the
   * service is back.
   */
  wake(): void {
    for (const wake of [...this.#waking]) wake()
  }

  /** How many waits are on: each a stream's, a socket's or a poll's before it tries again. */
  get waiting(): number {
    return this.#waking.size
  }

  /** Waits `ms`, or less if woken; rejects if `signal` aborts first. */
  pause(ms: number, signal?: AbortSignal): Promise<void> {
    return new Promise((resolve, reject) => {
      if (signal?.aborted === true) return reject(signal.reason)
      // However it ends, the wait is let go: else every poll would be kept for good.
      const end = () => {
        clearTimeout(timer)
        this.#waking.delete(wake)
        signal?.removeEventListener('abort', abort)
      }
      const wake = () => {
        end()
        resolve()
      }
      const abort = () => {
        end()
        reject(signal?.reason)
      }
      const timer = setTimeout(wake, ms)
      this.#waking.add(wake)
      signal?.addEventListener('abort', abort, { once: true })
    })
  }

  /**
   * Follows the server-sent events at `url`, telling `onMessage` of each, until the returned
   * function is called or `signal` aborts. A stream that breaks, or a service that gives no
   * answer, or one of 5xx, is followed again after a wait: 250 ms, doubling to 5 s. One of 401 is
   * followed again once the token is given, and so is one ended as the browser signs out. Any
   * other answer that isn't a success ends it.
   */
  events(url: URL, onMessage: (message: SseMessage) => void, options: StreamOptions = {}) {
    return this.#follow(url, 'text/event-stream', options, async (body) => {
      for await (const message of parseEventStream(textChunks(body))) onMessage(message)
    })
  }

  /**
   * Follows the server-sent events at `url` with every other follower of them: one request,
   * however many follow, as each holds one of the browser's six connections to the service.
   * It starts with the first follower, and stops `LINGER` after the last has left. Returns
   * the function that leaves.
   */
  listen(url: URL, listener: StreamListener): () => void {
    const key = url.href
    let shared = this.#shared.get(key)
    if (shared === undefined) {
      const listeners = new Set<StreamListener>()
      const each = (tell: (listener: StreamListener) => void) => {
        for (const one of [...listeners]) tell(one)
      }
      const stop = this.events(url, (message) => each((one) => one.message?.(message)), {
        onOpen: () => {
          created.open = true
          each((one) => one.opened?.())
        },
        onError: (error) => {
          created.open = false
          if (error.transient || error.kind === 'unauthenticated') each((one) => one.broke?.(error))
        },
        onEnd: (error) => {
          clearTimeout(created.closing)
          if (this.#shared.get(key) === created) this.#shared.delete(key)
          each((one) => one.ended?.(error))
        },
      })
      const created: Shared = { listeners, stop, open: false, closing: undefined }
      shared = created
      this.#shared.set(key, created)
    }
    const joined = shared
    clearTimeout(joined.closing)
    joined.closing = undefined
    joined.listeners.add(listener)
    if (joined.open) listener.opened?.()
    let left = false
    return () => {
      if (left) return
      left = true
      joined.listeners.delete(listener)
      if (joined.listeners.size > 0 || this.#shared.get(key) !== joined) return
      joined.closing = setTimeout(() => {
        if (joined.listeners.size > 0) return
        joined.stop()
        this.#shared.delete(key)
      }, LINGER)
    }
  }

  /**
   * Follows a Thing's property changes and events, as `followed` names them, over the Thing's
   * socket at `url` (`socket.ts`), with every other follower of it: one socket a Thing, however
   * many follow, and none of the browser's six connections. It opens with the first follower, and
   * closes `LINGER` after the last has left. Returns the function that leaves.
   */
  observe(url: URL, followed: Followed, listener: SocketListener): () => void {
    const key = url.href
    let shared = this.#sockets.get(key)
    if (shared === undefined || shared.socket.closed) {
      const created: SharedSocket = {
        socket: new ThingSocket(this.#socketHost, url, () => this.#linger(key, created)),
        closing: undefined,
      }
      shared = created
      this.#sockets.set(key, created)
    }
    clearTimeout(shared.closing)
    shared.closing = undefined
    return shared.socket.follow(followed, listener)
  }

  /** No one follows the socket at `key` any more: it closes `LINGER` from now, unless one comes. */
  #linger(key: string, shared: SharedSocket): void {
    if (this.#sockets.get(key) !== shared) return
    clearTimeout(shared.closing)
    shared.closing = setTimeout(() => {
      if (shared.socket.followers > 0) return
      shared.socket.close()
      this.#sockets.delete(key)
    }, LINGER)
  }

  /**
   * Follows the MJPEG stream at `url`, telling `onFrame` of each frame's bytes, as `events`
   * follows its stream.
   */
  frames(url: URL, onFrame: (jpeg: Uint8Array<ArrayBuffer>) => void, options: StreamOptions = {}) {
    return this.#follow(url, 'multipart/x-mixed-replace', options, async (body, response) => {
      const boundary = multipartBoundary(response.headers.get('Content-Type'))
      if (boundary === undefined) {
        throw new ApiError('refused', `the answer from ${url.pathname} isn't an MJPEG stream`, {
          status: response.status,
        })
      }
      for await (const frame of parseMultipart(byteChunks(body), boundary)) onFrame(frame)
    })
  }

  /** Requests `url` and reads its answer with `read`, again after each break. */
  #follow(
    url: URL,
    accept: string,
    options: StreamOptions,
    read: (body: ReadableStream<Uint8Array>, response: Response) => Promise<void>,
  ): () => void {
    const controller = new AbortController()
    const stop = () => controller.abort()
    if (options.signal?.aborted === true) stop()
    else options.signal?.addEventListener('abort', stop, { once: true })
    const signal = controller.signal

    const follow = async () => {
      let wait = FIRST_RETRY
      while (!signal.aborted) {
        // Each attempt has its own signal, ended with it, so that a broken body lets go of
        // its connection, and the stream's signal gathers no listener an attempt.
        const attempt = new AbortController()
        const stopAttempt = () => attempt.abort(signal.reason)
        signal.addEventListener('abort', stopAttempt, { once: true })
        const sent = this.token.current
        // Signing out ends what the token opened: the stream is followed again with the next.
        let signedOut = false
        const leaveToken = this.token.onForget(() => {
          if (sent === undefined) return
          signedOut = true
          attempt.abort(unanswered('aborted'))
        })
        let needsToken = false
        let openedAt: number | undefined
        try {
          const response = await this.#answer(url, accept, attempt, signal, sent)
          if (response.body === null) throw new ApiError('server', 'the stream has no body')
          openedAt = performance.now()
          this.#open += 1
          options.onOpen?.()
          await read(response.body, response)
          throw new ApiError('network', 'the stream ended')
        } catch (e) {
          if (signal.aborted) break
          const error = signedOut
            ? new ApiError('unauthenticated', 'the browser signed out')
            : e instanceof ApiError
              ? e
              : unanswered('network', e)
          options.onError?.(error)
          if (error.kind === 'unauthenticated') {
            needsToken = true
          } else if (!error.transient) {
            options.onEnd?.(error)
            break
          } else {
            this.#trouble(error)
          }
        } finally {
          leaveToken()
          signal.removeEventListener('abort', stopAttempt)
          attempt.abort()
          if (openedAt !== undefined) {
            this.#open -= 1
            if (performance.now() - openedAt >= STEADY) wait = FIRST_RETRY
          }
        }
        try {
          if (needsToken) {
            // Followed again at once with the token, once it is given: once signed out, only if
            // the service still wants one, as signing out refuses nothing.
            await (signedOut ? this.token.needed(signal) : this.token.refused(sent, signal))
            wait = FIRST_RETRY
            continue
          }
          await this.pause(wait, signal)
        } catch {
          break
        }
        wait = Math.min(wait * 2, LONGEST_RETRY)
      }
      options.signal?.removeEventListener('abort', stop)
    }
    void follow()
    return stop
  }

  /**
   * The answer to a stream's request, through `attempt`, with the token `sent`: its headers within
   * the time limit, and its body for as long as the stream's `signal` lasts.
   */
  async #answer(
    url: URL,
    accept: string,
    attempt: AbortController,
    signal: AbortSignal,
    sent: string | undefined,
  ): Promise<Response> {
    let late = false
    const timer = setTimeout(() => {
      late = true
      attempt.abort(new DOMException(`no answer within ${this.#timeLimit} ms`, 'TimeoutError'))
    }, this.#timeLimit)
    try {
      const response = await this.#fetch(url, {
        headers: { Accept: accept, ...this.#headersWith(sent) },
        signal: attempt.signal,
      })
      if (!response.ok) throw await fromResponse(response)
      return response
    } catch (e) {
      if (signal.aborted) throw unanswered('aborted', e)
      if (late) throw unanswered('timeout', e)
      throw e instanceof ApiError ? e : unanswered('network', e)
    } finally {
      clearTimeout(timer)
    }
  }
}
