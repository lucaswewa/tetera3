/**
 * MJPEG streams to `ImageBitmap`s, shared by their viewers (ADR-0022), after microscope's live
 * streams: viewers of one stream share one request, each frame is decoded once, and the newest
 * frame wins, as a viewer wants what the camera sees now, not what it saw.
 */
import type { Client } from './client'
import type { ApiError } from './errors'

/** Where a shared stream stands: before its first frame, showing frames, or failing (and trying again). */
export type FrameState = 'connecting' | 'live' | 'error'

/** A viewer of a shared stream. */
export interface FrameViewer {
  /** A new frame, decoded. It is closed when this returns: it is to be drawn now. */
  onFrame(frame: ImageBitmap): void
  /** The stream's state: when the viewer joins, and whenever it changes. */
  onState?(state: FrameState, error?: ApiError): void
}

/** How a shared stream is shown. The first viewer's options apply to it. */
export interface FrameOptions {
  /** The most frames a second to decode and show. */
  maxFps?: number | undefined
  /** How long a stream nobody watches stays open, ms, in case a viewer comes straight back. */
  linger?: number | undefined
  /** Decodes a frame: by default, `createImageBitmap`. */
  decode?: ((jpeg: Uint8Array<ArrayBuffer>) => Promise<ImageBitmap>) | undefined
}

/** The default cap on frames a second: a display's, which no preview needs more than. */
export const MAX_FPS = 30

/** The default linger, ms: long enough to switch between two pages that both show the stream. */
export const FRAMES_LINGER = 1_000

/** What a shared stream has counted. */
export interface FrameCounts {
  /** Frames received. */
  readonly received: number
  /** Frames decoded and shown. */
  readonly shown: number
  /** Frames a newer one replaced before they were decoded. */
  readonly dropped: number
  /** Frames that couldn't be decoded. */
  readonly broken: number
}

const shared = new WeakMap<Client, Map<string, SharedFrames>>()

/**
 * Watches the MJPEG stream at `url` through `client`. Viewers of one URL share one request,
 * and each frame is decoded once. The request stops when the last viewer has been gone for
 * `linger`. A viewer that is hidden should leave, and watch again when it shows. Returns the
 * function that leaves.
 */
export function watchFrames(
  client: Client,
  url: URL,
  viewer: FrameViewer,
  options: FrameOptions = {},
): () => void {
  let streams = shared.get(client)
  if (streams === undefined) shared.set(client, (streams = new Map()))
  const all = streams
  const key = url.href
  let stream = all.get(key)
  if (stream === undefined) {
    const created: SharedFrames = new SharedFrames(client, url, options, () => {
      // This one alone: one refused is let go at once, and another may be shared in its place.
      if (all.get(key) === created) all.delete(key)
    })
    stream = created
    all.set(key, created)
  }
  const joined = stream
  joined.add(viewer)
  let left = false
  return () => {
    if (!left) joined.remove(viewer)
    left = true
  }
}

/** What the shared stream at `url` has counted, if one is open. */
export function frameCounts(client: Client, url: URL): FrameCounts | undefined {
  return shared.get(client)?.get(url.href)?.counts
}

async function decodeJpeg(jpeg: Uint8Array<ArrayBuffer>): Promise<ImageBitmap> {
  return createImageBitmap(new Blob([jpeg], { type: 'image/jpeg' }))
}

/** One request, and its viewers. */
class SharedFrames {
  readonly #viewers = new Set<FrameViewer>()
  readonly #options: FrameOptions
  readonly #closed: () => void
  readonly #stop: () => void
  #state: FrameState = 'connecting'
  #error: ApiError | undefined
  #closing: ReturnType<typeof setTimeout> | undefined
  #ended = false
  /** The newest frame not yet shown: older ones are dropped. */
  #latest: Uint8Array<ArrayBuffer> | undefined
  #showing = false
  #shownAt = Number.NEGATIVE_INFINITY
  #counts = { received: 0, shown: 0, dropped: 0, broken: 0 }

  constructor(client: Client, url: URL, options: FrameOptions, closed: () => void) {
    this.#options = options
    this.#closed = closed
    this.#stop = client.frames(url, (jpeg) => this.#receive(jpeg), {
      onError: (error) => this.#setState('error', error),
      // Refused for good, its error told: the next viewer to watch asks again, as the client's
      // shared streams do. Its viewers keep it until they leave.
      onEnd: () => this.#closed(),
    })
  }

  get counts(): FrameCounts {
    return { ...this.#counts }
  }

  add(viewer: FrameViewer): void {
    clearTimeout(this.#closing)
    this.#closing = undefined
    this.#viewers.add(viewer)
    viewer.onState?.(this.#state, this.#error)
  }

  remove(viewer: FrameViewer): void {
    this.#viewers.delete(viewer)
    if (this.#viewers.size > 0) return
    this.#closing = setTimeout(() => {
      this.#ended = true
      this.#stop()
      this.#closed()
    }, this.#options.linger ?? FRAMES_LINGER)
  }

  #setState(state: FrameState, error?: ApiError): void {
    this.#state = state
    this.#error = error
    for (const viewer of [...this.#viewers]) viewer.onState?.(state, error)
  }

  #receive(jpeg: Uint8Array<ArrayBuffer>): void {
    this.#counts.received += 1
    if (this.#state !== 'live') this.#setState('live')
    if (this.#latest !== undefined) this.#counts.dropped += 1
    this.#latest = jpeg
    void this.#show()
  }

  /** Shows the newest frame, then any newer one, no faster than the cap. */
  async #show(): Promise<void> {
    if (this.#showing) return
    this.#showing = true
    const interval = 1000 / (this.#options.maxFps ?? MAX_FPS)
    const decode = this.#options.decode ?? decodeJpeg
    try {
      while (this.#latest !== undefined && !this.#ended) {
        const wait = this.#shownAt + interval - performance.now()
        if (wait > 0) await new Promise((resolve) => setTimeout(resolve, wait))
        const jpeg = this.#latest
        this.#latest = undefined
        if (this.#ended || jpeg === undefined) break
        let frame: ImageBitmap
        try {
          frame = await decode(jpeg)
        } catch {
          // A broken frame is skipped.
          this.#counts.broken += 1
          continue
        }
        if (this.#ended) {
          frame.close()
          break
        }
        this.#shownAt = performance.now()
        this.#counts.shown += 1
        for (const viewer of [...this.#viewers]) viewer.onFrame(frame)
        frame.close()
      }
    } finally {
      this.#showing = false
    }
  }
}
