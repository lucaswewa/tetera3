/**
 * The live image's WebSocket (ADR-0023), on P1.10's `BinaryStream`, which opens it again after it
 * closes and sends its parameters at each opening. Ported from Tetera's preview stream and client
 * (`web/src/api/preview/{stream,client}.ts`), on the page's own thread, without a worker:
 *
 * - the page sends its whole state in each message: the viewport it shows the image in, the most
 *   frames a second, and the last frame it drew;
 * - each frame's header is read, and its JPEG decoded. The newest frame wins: one that comes while
 *   another decodes replaces any still waiting;
 * - a frame is acknowledged once it has been drawn, never before, so the service, which sends at
 *   most two frames ahead (decision 18), never runs ahead of what is on the screen;
 * - a JPEG that doesn't decode is acknowledged all the same, so the service goes on;
 * - a message that isn't a frame this app can read stops the stream, and says why.
 */
import { BinaryStream, MAX_FPS, type Client, type FrameState } from '../../api'
import { readFrame, type FrameHeader, type PreviewFrame } from './header'

/** What the page asks the service for, besides the last frame it drew (decision 17). */
export interface PreviewAsk {
  /** The viewport, device pixels: the largest preview the page can show. */
  readonly width: number
  readonly height: number
  /** The most frames a second. */
  readonly max_rate?: number
  /** The JPEG's quality, 1 to 100: the service's own unless asked. */
  readonly quality?: number
}

/** A whole state, as each message sends it. */
interface PreviewState extends PreviewAsk {
  /** The last frame drawn, by its sequence number: none on a socket that has drawn none. */
  readonly ack?: number
}

/** What the socket's viewer is told. */
export interface SocketViewer {
  /** A frame, decoded, and its header. It is closed when this returns: it is to be drawn now. */
  onFrame(frame: ImageBitmap, header: FrameHeader): void
  /** The stream's state, whenever it changes, and why when it fails. */
  onState?(state: FrameState, why?: string): void
}

/** How a socket decodes its frames. */
export interface SocketOptions {
  /** Decodes a frame: by default, `createImageBitmap`. */
  decode?: ((jpeg: Uint8Array<ArrayBuffer>) => Promise<ImageBitmap>) | undefined
}

/** What a socket has counted. */
export interface SocketCounts {
  /** Frames received. */
  readonly received: number
  /** Frames drawn. */
  readonly shown: number
  /** Frames a newer one replaced before they were decoded. */
  readonly replaced: number
  /** Frames that couldn't be decoded. */
  readonly broken: number
}

async function decodeJpeg(jpeg: Uint8Array<ArrayBuffer>): Promise<ImageBitmap> {
  return createImageBitmap(new Blob([jpeg], { type: 'image/jpeg' }))
}

/** A frame waiting to be decoded, and the opening of the socket it came on. */
interface Waiting {
  readonly frame: PreviewFrame
  readonly opening: number
}

/** The preview's WebSocket, followed until it is closed. */
export class PreviewSocket {
  readonly #viewer: SocketViewer
  readonly #decode: (jpeg: Uint8Array<ArrayBuffer>) => Promise<ImageBitmap>
  readonly #stream: BinaryStream<PreviewState>
  #ask: PreviewAsk
  #ack: number | undefined
  /** Each opening of the socket counts one: a frame from an earlier one is let go. */
  #opening = 0
  #state: FrameState = 'connecting'
  #waiting: Waiting | undefined
  #decoding = false
  #closed = false
  #counts = { received: 0, shown: 0, replaced: 0, broken: 0 }

  constructor(
    client: Client,
    url: URL,
    viewer: SocketViewer,
    ask: PreviewAsk,
    options: SocketOptions = {},
  ) {
    this.#viewer = viewer
    this.#decode = options.decode ?? decodeJpeg
    this.#ask = { max_rate: MAX_FPS, ...ask }
    this.#stream = new BinaryStream<PreviewState>(
      client,
      url,
      {
        message: (data) => this.#receive(data),
        refused: (why) => this.#setState('error', `the service refused what was asked: ${why}`),
        state: (state) => {
          if (state !== 'connecting') return
          // Opened again: the service forgot the frames drawn, and the state is sent afresh.
          this.#opening += 1
          this.#ack = undefined
          this.#waiting = undefined
          this.#stream.set(this.#whole())
          this.#setState('connecting')
        },
      },
      this.#whole(),
    )
  }

  /** What it has counted. */
  get counts(): SocketCounts {
    return { ...this.#counts }
  }

  /** What it asks for now. */
  get asked(): PreviewAsk {
    return this.#ask
  }

  /** Asks for `ask` from now on: sent at once, if it is new. */
  ask(ask: PreviewAsk): void {
    const next = { max_rate: MAX_FPS, ...ask }
    const now = this.#ask
    if (
      next.width === now.width &&
      next.height === now.height &&
      next.max_rate === now.max_rate &&
      next.quality === now.quality
    ) {
      return
    }
    this.#ask = next
    this.#stream.set(this.#whole())
  }

  /** Closes it for good. */
  close(): void {
    if (this.#closed) return
    this.#closed = true
    this.#waiting = undefined
    this.#stream.close()
  }

  #whole(): PreviewState {
    return this.#ack === undefined ? this.#ask : { ...this.#ask, ack: this.#ack }
  }

  #setState(state: FrameState, why?: string): void {
    if (state === this.#state && why === undefined) return
    this.#state = state
    this.#viewer.onState?.(state, why)
  }

  #receive(data: ArrayBuffer): void {
    if (this.#closed) return
    let frame: PreviewFrame
    try {
      frame = readFrame(data)
    } catch (e) {
      // Not a frame this app can read: the stream stops, until it is asked for again.
      this.close()
      this.#setState('error', e instanceof Error ? e.message : String(e))
      return
    }
    this.#counts.received += 1
    if (this.#waiting !== undefined) this.#counts.replaced += 1
    this.#waiting = { frame, opening: this.#opening }
    void this.#show()
  }

  /** Decodes and draws the newest frame, then any newer one, acknowledging each once drawn. */
  async #show(): Promise<void> {
    if (this.#decoding) return
    this.#decoding = true
    try {
      while (this.#waiting !== undefined && !this.#closed) {
        const { frame, opening } = this.#waiting
        this.#waiting = undefined
        let bitmap: ImageBitmap
        try {
          bitmap = await this.#decode(frame.jpeg)
        } catch {
          // Passed over, and acknowledged, so the service sends the next.
          this.#counts.broken += 1
          if (opening === this.#opening) this.#acknowledge(frame.header.sequence)
          continue
        }
        if (this.#closed || opening !== this.#opening) {
          bitmap.close()
          continue
        }
        this.#setState('live')
        this.#counts.shown += 1
        this.#viewer.onFrame(bitmap, frame.header)
        bitmap.close()
        this.#acknowledge(frame.header.sequence)
      }
    } finally {
      this.#decoding = false
    }
  }

  /** Every frame up to `sequence` drawn: said in the whole state, as each message is. */
  #acknowledge(sequence: number): void {
    this.#ack = sequence
    this.#stream.set(this.#whole())
  }
}
