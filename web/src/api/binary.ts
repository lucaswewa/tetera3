/**
 * Binary streams (ADR-0022): teta-wot's WebSockets of binary messages, such as a camera's raw
 * frames, each a link of the Thing's with the media type `application/octet-stream` and the
 * subprotocol `websocket`. The client sets the stream's parameters with JSON text messages:
 * teta-wot keeps one message for a client, and the newest replaces one not yet taken, so a slow
 * client is never behind. A refused parameter is answered `{"error": "…"}`, and changes nothing.
 *
 * A socket that closes is opened again after a wait, 250 ms, doubling to 5 s, and its
 * parameters are sent again, as the service forgets them; the wait is the first again once
 * messages come. The browser's WebSocket can't send a header: M2's token will need its own way.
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

/** A binary stream, followed until it is closed. */
export class BinaryStream<Parameters = unknown> {
  readonly url: URL
  readonly #client: Client
  readonly #listener: BinaryListener
  #parameters: Parameters | undefined
  #socket: SocketLike | undefined
  #state: BinaryState = 'connecting'
  #wait = FIRST_RETRY
  readonly #stop = new AbortController()

  constructor(client: Client, url: URL, listener: BinaryListener, parameters?: Parameters) {
    this.#client = client
    this.url = url
    this.#listener = listener
    this.#parameters = parameters
    markRaw(this)
    this.#connect()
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
    this.#setState('connecting')
    socket.onopen = () => {
      this.#setState('open')
      this.#send()
    }
    socket.onmessage = (message) => this.#read(message.data)
    // A socket that fails closes too: its close is what's answered.
    socket.onerror = () => undefined
    socket.onclose = () => {
      this.#forget()
      this.#retry()
    }
  }

  /** Opens the socket again after a wait, which the client's `wake` cuts short. */
  #retry(): void {
    if (this.#stop.signal.aborted) return
    this.#setState('connecting')
    const wait = this.#wait
    this.#wait = Math.min(wait * 2, LONGEST_RETRY)
    this.#client.pause(wait, this.#stop.signal).then(
      () => this.#connect(),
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
