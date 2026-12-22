/**
 * The client of the service's API (ADR-0022), after microscope's WoT client (its ADR-0014) and
 * Tetera's typed client (its ADR-0039). It sends JSON through `fetch`, with a time limit on each
 * call merged with its caller's abort; follows server-sent events and MJPEG streams through
 * `fetch` too, so that one header hook covers every request; and fails one way, as an
 * `ApiError`.
 *
 * Its URLs are the Things' descriptions' (`td.ts`), resolved against its root, `/api/v1/` on
 * the page's own origin. Only the entry points are written here: `thing_descriptions/` and
 * `things/`.
 */
import { markRaw } from 'vue'
import { ApiError, fromResponse, unanswered } from './errors'
import { parseMultipart, multipartBoundary } from './mjpeg'
import { byteChunks, parseEventStream, textChunks, type SseMessage } from './sse'
import type { ThingDescription } from './td'

/** Where the API is, on the service's origin (ADR-0015, ADR-0021). */
export const API_ROOT = '/api/v1/'

/** How long a call waits for its answer, unless told, ms. */
export const TIME_LIMIT = 10_000

/** The first wait before a stream that broke is followed again, ms: each is twice the last. */
export const FIRST_RETRY = 250

/** The longest wait before a stream is followed again, ms. */
export const LONGEST_RETRY = 5_000

/** How long a stream must stay open for the wait after it breaks to be the first again, ms. */
export const STEADY = 5_000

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
  /** Headers for every request, such as M2's `Authorization`. */
  headers?: (() => Record<string, string>) | undefined
  /** How long each call waits for its answer, unless told, ms. */
  timeLimit?: number | undefined
  /** Opens a WebSocket: by default the page's. */
  openSocket?: Opener | undefined
}

/** A call's limits: its caller's abort, and its time, ms. */
export interface RequestOptions {
  signal?: AbortSignal | undefined
  timeLimit?: number | undefined
}

/** A request: its method, its body sent as JSON whatever its value, and its limits. */
export interface RequestInit_ extends RequestOptions {
  method?: string | undefined
  /** The body, sent as JSON: `false`, `0` and `null` too. Left out, there is none. */
  body?: unknown
  /** The media type asked for: JSON unless told. */
  accept?: string | undefined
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

/** A signal that aborts at the caller's abort or at the time limit, whichever comes first. */
function limited({ signal, timeLimit = TIME_LIMIT }: RequestOptions) {
  const controller = new AbortController()
  let late = false
  const timer = setTimeout(() => {
    late = true
    controller.abort(new DOMException(`no answer within ${timeLimit} ms`, 'TimeoutError'))
  }, timeLimit)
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
  /** The stream broke, or couldn't be opened: it is followed again after a wait. */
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

/** The client of one service. */
export class Client {
  /** The API's root, such as `http://127.0.0.1:5000/api/v1/`. */
  readonly root: URL
  /** Opens a WebSocket, for the binary streams. */
  readonly openSocket: Opener
  readonly #fetch: typeof globalThis.fetch
  readonly #headers: () => Record<string, string>
  readonly #timeLimit: number
  readonly #troubled = new Set<(error: ApiError) => void>()
  readonly #waking = new Set<() => void>()
  readonly #shared = new Map<string, Shared>()
  #open = 0

  constructor(options: ClientOptions = {}) {
    this.root = new URL(options.root ?? API_ROOT, globalThis.location?.href)
    // Called as a function, not a method: the page's own fetch refuses any other `this`.
    const fetch = options.fetch ?? ((input, init) => globalThis.fetch(input, init))
    this.#fetch = fetch
    this.#headers = options.headers ?? (() => ({}))
    this.#timeLimit = options.timeLimit ?? TIME_LIMIT
    this.openSocket = options.openSocket ?? ((url) => new WebSocket(url))
    // Never made reactive: a proxy can't reach its private fields.
    markRaw(this)
  }

  /** `path` resolved against the API's root: `things/` is `/api/v1/things/`. */
  url(path: string): URL {
    return new URL(path, this.root)
  }

  /** How many streams are open: each holds one of the browser's six connections to the service. */
  get openStreams(): number {
    return this.#open
  }

  /** Every Thing's description, by its name. */
  async descriptions(options: RequestOptions = {}): Promise<Record<string, ThingDescription>> {
    return (await this.request(this.url('thing_descriptions/'), options)) as Record<
      string,
      ThingDescription
    >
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

  /** Downloads `url`, such as a capture's archive, as a blob. */
  async download(url: URL, options: RequestOptions = {}): Promise<Blob> {
    return this.call(url, { ...options, accept: '*/*' }, (response) => response.blob())
  }

  /** Sends a request, and reads its answer with `read`, within the call's limits. */
  async call<T>(
    url: URL,
    init: RequestInit_,
    read: (response: Response) => Promise<T>,
  ): Promise<T> {
    const limit = limited({ signal: init.signal, timeLimit: init.timeLimit ?? this.#timeLimit })
    const headers: Record<string, string> = {
      Accept: init.accept ?? 'application/json',
      ...this.#headers(),
    }
    const hasBody = 'body' in init && init.body !== undefined
    if (hasBody) headers['Content-Type'] = 'application/json'
    try {
      const response = await this.#fetch(url, {
        method: init.method ?? 'GET',
        headers,
        body: hasBody ? JSON.stringify(init.body) : undefined,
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
   * Tells `listener` of each call that had no answer, or an answer of 5xx, and of each stream
   * that broke: the connection checks the service at once. Returns the function that stops.
   */
  onTrouble(listener: (error: ApiError) => void): () => void {
    this.#troubled.add(listener)
    return () => this.#troubled.delete(listener)
  }

  #trouble(error: ApiError): void {
    for (const listener of [...this.#troubled]) listener(error)
  }

  /** Cuts short each stream's wait before it is followed again: the service is back. */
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
   * answer, or one of 5xx, is followed again after a wait: 250 ms, doubling to 5 s; any other
   * answer that isn't a success ends it.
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
          if (error.transient) each((one) => one.broke?.(error))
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
        let openedAt: number | undefined
        try {
          const response = await this.#answer(url, accept, attempt, signal)
          if (response.body === null) throw new ApiError('server', 'the stream has no body')
          openedAt = performance.now()
          this.#open += 1
          options.onOpen?.()
          await read(response.body, response)
          throw new ApiError('network', 'the stream ended')
        } catch (e) {
          if (signal.aborted) break
          const error = e instanceof ApiError ? e : unanswered('network', e)
          options.onError?.(error)
          if (!error.transient) {
            options.onEnd?.(error)
            break
          }
          this.#trouble(error)
        } finally {
          signal.removeEventListener('abort', stopAttempt)
          attempt.abort()
          if (openedAt !== undefined) {
            this.#open -= 1
            if (performance.now() - openedAt >= STEADY) wait = FIRST_RETRY
          }
        }
        try {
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
   * The answer to a stream's request, through `attempt`: its headers within the time limit,
   * and its body for as long as the stream's `signal` lasts.
   */
  async #answer(
    url: URL,
    accept: string,
    attempt: AbortController,
    signal: AbortSignal,
  ): Promise<Response> {
    let late = false
    const timer = setTimeout(() => {
      late = true
      attempt.abort(new DOMException(`no answer within ${this.#timeLimit} ms`, 'TimeoutError'))
    }, this.#timeLimit)
    try {
      const response = await this.#fetch(url, {
        headers: { Accept: accept, ...this.#headers() },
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
