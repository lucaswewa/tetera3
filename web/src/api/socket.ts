/**
 * A Thing's own WebSocket (ADR-0022): teta-wot's `{thing}/ws`, the form a Thing's description gives
 * each of its observable properties for `observeproperty`, and each of its events for
 * `subscribeevent`. One socket a Thing, which every follower of it on the page shares, as they
 * would share a stream of events: a WebSocket holds none of the six connections a browser makes to
 * a service over HTTP/1.1, which each stream of events held one of (P3.15).
 *
 * - **What is followed is asked for** as its followers come: `addPropertyObservation` for a
 *   property's changes, `addEventSubscription` for an event, one name a message, each once an
 *   opening. teta-wot gives the socket one subscription, which each widens and none narrows: what no
 *   one follows any more is still sent, and let go here, until the socket closes.
 * - **What it tells:** each `propertyStatus`, a property's new value, and each `event`, an event's
 *   data, to the followers of that name. teta-wot sends no first value, and doesn't say when it has
 *   taken what was asked: a follower is told the socket is open once what it follows is asked for.
 * - **A name refused,** one the Thing lacks or can't observe, is answered with an error: it is let
 *   go, and a follower left with nothing to follow is told it has ended.
 * - **A socket that closes,** or can't be opened, is opened again after a wait, 250 ms, doubling to
 *   5 s, which the client's `wake` cuts short; the first again once it stayed open for 5 s. Its
 *   followers are told of each break, and so is the client's `onTrouble`, as of a stream's.
 * - **The token** (ADR-0033) is the socket's first message while the service asks for one, as a
 *   binary stream's is (`binary.ts`): a socket closed with 1008 was refused it, and opens again once
 *   it is given; and signing out closes a socket that gave it, to open again with the next.
 */
import type { Opener, SocketLike } from './client'
import { ApiError, unanswered } from './errors'
import { FIRST_RETRY, LONGEST_RETRY, STEADY } from './retry'
import { POLICY_VIOLATION, type Token } from './token'

/** What a follower of a Thing's socket follows, by name. */
export interface Followed {
  /** The observable properties whose changes are told. */
  readonly properties?: readonly string[] | undefined
  /** The events whose data is told. */
  readonly events?: readonly string[] | undefined
}

/** A follower of a Thing's socket. Each part is optional. */
export interface SocketListener {
  /** A property followed changed: its new value. */
  property?(name: string, value: unknown): void
  /** An event followed: its data. */
  event?(name: string, data: unknown): void
  /** The socket is open, and has asked for what the follower follows: at once if it was open. */
  opened?(): void
  /**
   * The socket closed, or couldn't be opened: it is opened again after a wait, or, when the service
   * refused the token, once it is given.
   */
  broke?(error: ApiError): void
  /** Everything the follower follows was refused: it is told nothing more. */
  ended?(error: ApiError): void
}

/** What a Thing's socket needs of its client. */
export interface SocketHost {
  /** Opens a WebSocket. */
  readonly openSocket: Opener
  /** The service's token. */
  readonly token: Token
  /** Waits `ms`, or less if the client is woken; rejects if `signal` aborts first. */
  pause(ms: number, signal?: AbortSignal): Promise<void>
  /** Tells the client's `onTrouble` listeners of a break. */
  trouble(error: ApiError): void
}

/** What a name is followed for: a property's changes, or an event. */
type Kind = 'property' | 'event'

/** The message that asks for a name, by its kind. */
const ASK: Readonly<Record<Kind, string>> = {
  property: 'addPropertyObservation',
  event: 'addEventSubscription',
}

/** The kind of the name refused, by the operation teta-wot's refusal names. */
const REFUSED: Readonly<Record<string, Kind>> = {
  observeproperty: 'property',
  subscribeevent: 'event',
}

/** The WebSocket's `readyState` of an open socket. */
const OPEN = 1

/** The code a socket is closed with as it should be. */
const NORMAL = 1000

/** A follower, and what it follows yet, by kind. */
interface Follower {
  readonly listener: SocketListener
  readonly property: Set<string>
  readonly event: Set<string>
}

/** Whether `value` is a JSON object. */
function isObject(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

/** The error a refusal says: teta-wot's `error`, a problem in the Web Thing Protocol's style. */
function refusal(problem: Record<string, unknown>, name: string): ApiError {
  const status = Number(problem.status)
  const detail = typeof problem.detail === 'string' ? problem.detail : `${name} can't be followed`
  return new ApiError('refused', detail, {
    status: Number.isInteger(status) ? status : undefined,
    body: problem,
  })
}

/** A Thing's socket, open while it is followed, and opened again after each break. */
export class ThingSocket {
  readonly url: URL
  readonly #host: SocketHost
  /** Told once the last follower has left, or been refused everything it followed. */
  readonly #idle: () => void
  readonly #followers = new Set<Follower>()
  /** What was asked for since the socket opened, by kind. */
  readonly #asked: Readonly<Record<Kind, Set<string>>> = { property: new Set(), event: new Set() }
  #socket: SocketLike | undefined
  #open = false
  #openedAt: number | undefined
  #wait = FIRST_RETRY
  /** The token the socket gave, if it gave one: the one it is refused, if it is. */
  #sent: string | undefined
  readonly #stop = new AbortController()

  /** The socket at `url`, opened through `host`, which tells `idle` once no one follows it. */
  constructor(host: SocketHost, url: URL, idle: () => void = () => undefined) {
    this.#host = host
    this.url = url
    this.#idle = idle
    const leaveToken = host.token.onForget(() => this.#signedOut())
    this.#stop.signal.addEventListener('abort', leaveToken, { once: true })
    this.#start()
  }

  /** Whether the socket is open, and has asked for what is followed. */
  get open(): boolean {
    return this.#open
  }

  /** How many follow it. */
  get followers(): number {
    return this.#followers.size
  }

  /** Whether it was closed for good. */
  get closed(): boolean {
    return this.#stop.signal.aborted
  }

  /**
   * Tells `listener` of what `followed` names, asked for now if the socket is open, else as it
   * opens. Returns the function that leaves.
   */
  follow(followed: Followed, listener: SocketListener): () => void {
    const follower: Follower = {
      listener,
      property: new Set(followed.properties ?? []),
      event: new Set(followed.events ?? []),
    }
    this.#followers.add(follower)
    if (this.#open) {
      this.#ask(follower)
      listener.opened?.()
    }
    return () => {
      if (this.#followers.delete(follower) && this.#followers.size === 0) this.#idle()
    }
  }

  /** Closes the socket for good: it isn't opened again. */
  close(): void {
    if (this.#stop.signal.aborted) return
    this.#stop.abort()
    const socket = this.#socket
    this.#forget()
    socket?.close(NORMAL, 'no one follows the Thing')
  }

  /** Opens the socket once it may: at once, unless the service wants a token and none is kept. */
  #start(): void {
    if (this.#stop.signal.aborted) return
    const token = this.#host.token
    if (token.ready) {
      this.#connect()
      return
    }
    token.needed(this.#stop.signal).then(
      () => this.#connect(),
      () => undefined,
    )
  }

  #connect(): void {
    if (this.#stop.signal.aborted) return
    let socket: SocketLike
    try {
      socket = this.#host.openSocket(this.url.href)
    } catch (e) {
      this.#broke(unanswered('network', e))
      return
    }
    this.#socket = socket
    this.#sent = undefined
    socket.onopen = () => this.#opened(socket)
    socket.onmessage = (message) => this.#read(message.data)
    // A socket that fails closes too: its close is what's answered.
    socket.onerror = () => undefined
    socket.onclose = (event) => this.#closed(event)
  }

  /** The socket opened: the token given first, then what is followed asked for, and told. */
  #opened(socket: SocketLike): void {
    const token = this.#host.token
    const first = token.firstMessage()
    if (first !== undefined) {
      this.#sent = token.current
      socket.send(first)
    }
    this.#open = true
    this.#openedAt = performance.now()
    this.#asked.property.clear()
    this.#asked.event.clear()
    const followers = [...this.#followers]
    for (const follower of followers) this.#ask(follower)
    for (const follower of followers) {
      if (this.#socket !== socket) return
      if (this.#followers.has(follower)) follower.listener.opened?.()
    }
  }

  /** Asks for what `follower` follows that wasn't asked for since the socket opened. */
  #ask(follower: Follower): void {
    const socket = this.#socket
    if (socket === undefined || socket.readyState !== OPEN) return
    for (const kind of ['property', 'event'] as const) {
      for (const name of follower[kind]) {
        if (this.#asked[kind].has(name)) continue
        this.#asked[kind].add(name)
        socket.send(JSON.stringify({ messageType: ASK[kind], data: { [name]: true } }))
      }
    }
  }

  /** What the socket told: a property's change, an event, or a name refused. */
  #read(data: unknown): void {
    if (typeof data !== 'string') return
    let told: unknown
    try {
      told = JSON.parse(data)
    } catch {
      return
    }
    if (!isObject(told)) return
    const named = told.data
    if (told.messageType === 'propertyStatus' && isObject(named)) {
      for (const [name, value] of Object.entries(named)) {
        this.#tell('property', name, (listener) => listener.property?.(name, value))
      }
    } else if (told.messageType === 'event' && isObject(named)) {
      for (const [name, occurrence] of Object.entries(named)) {
        const payload = isObject(occurrence) ? occurrence.data : undefined
        this.#tell('event', name, (listener) => listener.event?.(name, payload))
      }
    } else if (told.messageType === 'response') {
      this.#refused(told)
    }
  }

  /** Tells each follower of `name` of `kind`. */
  #tell(kind: Kind, name: string, tell: (listener: SocketListener) => void): void {
    for (const follower of [...this.#followers]) {
      if (follower[kind].has(name) && this.#followers.has(follower)) tell(follower.listener)
    }
  }

  /** A name refused: let go by those that follow it, and a follower left with none has ended. */
  #refused(told: Record<string, unknown>): void {
    const kind = REFUSED[String(told.operation)]
    const name = told.name
    // teta-wot answers only what it refuses; an answer without an error refuses nothing.
    if (kind === undefined || typeof name !== 'string' || !isObject(told.error)) return
    const error = refusal(told.error, name)
    let ended = false
    for (const follower of [...this.#followers]) {
      if (!follower[kind].delete(name)) continue
      if (follower.property.size > 0 || follower.event.size > 0) continue
      this.#followers.delete(follower)
      ended = true
      follower.listener.ended?.(error)
    }
    if (ended && this.#followers.size === 0) this.#idle()
  }

  /** The socket closed: opened again after a wait, or, refused its token, once it is given. */
  #closed(event: CloseEvent): void {
    const sent = this.#sent
    const openedAt = this.#openedAt
    this.#forget()
    if (openedAt !== undefined && performance.now() - openedAt >= STEADY) this.#wait = FIRST_RETRY
    if (event.code !== POLICY_VIOLATION) {
      this.#broke(unanswered('network'))
      return
    }
    this.#tellBroke(new ApiError('unauthenticated', 'the service refused the token'))
    this.#host.token.refused(sent, this.#stop.signal).then(
      () => {
        this.#wait = FIRST_RETRY
        this.#connect()
      },
      () => undefined,
    )
  }

  /** The socket broke, or couldn't be opened: told, and opened again after a wait. */
  #broke(error: ApiError): void {
    this.#tellBroke(error)
    this.#host.trouble(error)
    if (this.#stop.signal.aborted) return
    const wait = this.#wait
    this.#wait = Math.min(wait * 2, LONGEST_RETRY)
    this.#host.pause(wait, this.#stop.signal).then(
      () => this.#start(),
      () => undefined,
    )
  }

  #tellBroke(error: ApiError): void {
    for (const follower of [...this.#followers]) {
      if (this.#followers.has(follower)) follower.listener.broke?.(error)
    }
  }

  /**
   * The browser signed out: a socket that gave the token is closed, and opened again once it may,
   * with the next.
   */
  #signedOut(): void {
    const socket = this.#socket
    if (socket === undefined || this.#sent === undefined) return
    this.#forget()
    socket.close(NORMAL, 'the browser signed out')
    this.#tellBroke(new ApiError('unauthenticated', 'the browser signed out'))
    this.#wait = FIRST_RETRY
    this.#start()
  }

  /** Lets go of the socket, its handlers first, so nothing it does later is heard. */
  #forget(): void {
    const socket = this.#socket
    if (socket !== undefined) {
      socket.onopen = null
      socket.onmessage = null
      socket.onerror = null
      socket.onclose = null
    }
    this.#socket = undefined
    this.#sent = undefined
    this.#open = false
    this.#openedAt = undefined
  }
}
