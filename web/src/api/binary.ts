/**
 * Binary streams (ADR-0022): teta-wot's WebSockets of binary messages, such as a camera's raw
 * frames, each a link of the Thing's with the media type `application/octet-stream` and the
 * subprotocol `websocket`. The client sets the stream's parameters with JSON text messages:
 * teta-wot keeps one message for a client, and the newest replaces one not yet taken, so a slow
 * client is never behind. A refused parameter is answered `{"error": "…"}`, and changes nothing.
 *
 * A socket that closes is opened again after a wait, 250 ms, doubling to 5 s, and its
 * parameters are sent again, as the service forgets them; the wait is the first again once
 * messages come.
 *
 * **The token** (ADR-0033): a browser's WebSocket can't send a header, so while the service asks
 * for the token, each socket sends it first, `{"authorization": "Bearer <token>"}`, before its
 * parameters. While the service asks for one and none is kept, no socket is opened until one is
 * given. A socket the service closes with 1008, a policy violation, was refused its token: it is
 * opened again once the token is given. Signing out closes the socket, to be opened again with the
 * next.
 */
import { markRaw } from 'vue'
import { FIRST_RETRY, LONGEST_RETRY, type Client, type SocketLike } from './client'

/** Where a binary stream stands. */
export type BinaryState = 'connecting' | 'open' | 'closed'

/** What a binary stream's follower is told. Each part is optional. */
export interface BinaryListener {
  /** A message: its bytes. */
  message?(data: ArrayBuffer): void
  /** The service refused the parameters sent: its words. They are as they were. */
  refused?(why: string): void
  /** The stream's state, whenever it changes. */
  state?(state: BinaryState): void
}

/** The WebSocket's `readyState` of an open socket. */
const OPEN = 1

/** The code a WebSocket is closed with when the service refuses its token: a policy violation. */
export const POLICY_VIOLATION = 1008

/** A binary stream, followed until it is closed. */
export class BinaryStream<Parameters = unknown> {
  readonly url: URL
  readonly #client: Client
  readonly #listener: BinaryListener
  #parameters: Parameters | undefined
  #socket: SocketLike | undefined
  #state: BinaryState = 'connecting'
  #wait = FIRST_RETRY
  /** The token the open socket gave, if it gave one: the one it is refused, if it is. */
  #sent: string | undefined
  readonly #stop = new AbortController()

  constructor(client: Client, url: URL, listener: BinaryListener, parameters?: Parameters) {
    this.#client = client
    this.url = url
    this.#listener = listener
    this.#parameters = parameters
    markRaw(this)
    const leaveToken = client.token.onForget(() => this.#signedOut())
    this.#stop.signal.addEventListener('abort', leaveToken, { once: true })
    this.#open()
  }

  /** Where it stands. */
  get state(): BinaryState {
    return this.#state
  }

  /** The parameters sent at each opening. */
  get parameters(): Parameters | undefined {
    return this.#parameters
  }

  /** Sets the stream's parameters: sent now if the socket is open, and at each opening. */
  set(parameters: Parameters): void {
    this.#parameters = parameters
    if (this.#socket?.readyState === OPEN) this.#send()
  }

  /** Closes the stream: it isn't opened again. */
  close(): void {
    if (this.#stop.signal.aborted) return
    this.#stop.abort()
    const socket = this.#socket
    this.#forget()
    socket?.close(1000, 'no one follows the stream')
    this.#setState('closed')
  }

  #setState(state: BinaryState): void {
    if (state === this.#state) return
    this.#state = state
    this.#listener.state?.(state)
  }

  #send(): void {
    if (this.#parameters !== undefined) this.#socket?.send(JSON.stringify(this.#parameters))
  }

  /** Lets go of the socket, its handlers first, so nothing it does later is heard. */
  #forget(): void {
    const socket = this.#socket
    if (socket !== undefined) {
      socket.onopen = socket.onmessage = socket.onerror = null
      socket.onclose = null
    }
    this.#socket = undefined
    this.#sent = undefined
  }

  /** Opens the socket once it may: at once, unless the service wants a token and none is kept. */
  #open(): void {
    if (this.#stop.signal.aborted) return
    this.#setState('connecting')
    const token = this.#client.token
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
      socket = this.#client.openSocket(this.url.href)
    } catch {
      this.#retry()
      return
    }
    socket.binaryType = 'arraybuffer'
    this.#socket = socket
    this.#sent = undefined
    this.#setState('connecting')
    socket.onopen = () => {
      const token = this.#client.token
      const first = token.firstMessage()
      if (first !== undefined) {
        this.#sent = token.current
        socket.send(first)
      }
      this.#setState('open')
      this.#send()
    }
    socket.onmessage = (message) => this.#read(message.data)
    // A socket that fails closes too: its close is what's answered.
    socket.onerror = () => undefined
    socket.onclose = (event) => {
      const sent = this.#sent
      this.#forget()
      if (event.code === POLICY_VIOLATION) this.#refused(sent)
      else this.#retry()
    }
  }

  /** The service refused the token `sent`, or its lack: opened again once the token is given. */
  #refused(sent: string | undefined): void {
    if (this.#stop.signal.aborted) return
    this.#setState('connecting')
    this.#client.token.refused(sent, this.#stop.signal).then(
      () => {
        this.#wait = FIRST_RETRY
        this.#connect()
      },
      () => undefined,
    )
  }

  /**
   * The browser signed out: a socket that gave the token is closed, and opened again once it may,
   * with the next.
   */
  #signedOut(): void {
    const socket = this.#socket
    if (socket === undefined || this.#sent === undefined) return
    this.#forget()
    socket.close(1000, 'the browser signed out')
    this.#wait = FIRST_RETRY
    this.#open()
  }

  /** Opens the socket again after a wait, which the client's `wake` cuts short. */
  #retry(): void {
    if (this.#stop.signal.aborted) return
    this.#setState('connecting')
    const wait = this.#wait
    this.#wait = Math.min(wait * 2, LONGEST_RETRY)
    this.#client.pause(wait, this.#stop.signal).then(
      () => this.#open(),
      () => undefined,
    )
  }

  #read(data: unknown): void {
    if (data instanceof ArrayBuffer) {
      this.#wait = FIRST_RETRY
      this.#listener.message?.(data)
      return
    }
    if (typeof data !== 'string') return
    let told: unknown
    try {
      told = JSON.parse(data)
    } catch {
      return
    }
    if (typeof told === 'object' && told !== null && 'error' in told) {
      this.#listener.refused?.(String(told.error))
    }
  }
}
