/**
 * A preview frame as the service sends it over its WebSocket (ADR-0023, decision 16): a header,
 * every number in it little-endian, then the JPEG. The header is 96 bytes. One of 72 doesn't say
 * what the frame shows, and one of 64 has no latency. A longer one is read as far as it is known,
 * so that fields can be added at its end. Ported from Tetera's `web/src/api/preview/header.ts`.
 */

/** What starts every frame's header. */
export const MAGIC = 'TPV1'

/** The shortest header, the first: without the latency. */
export const FIRST_HEADER = 64

/** The header with the latency, before it said what the frame shows. */
export const LATENCY_HEADER = 72

/** The header as the service writes it now. */
export const HEADER = 96

/** The payload's format: a JPEG, the only one. */
export const JPEG = 1

/** The latency's value before any frame has been acknowledged. */
const NO_LATENCY = 0xffff_ffff

/** What a frame shows, in the camera's frame's pixels. */
export interface FrameShown {
  /** The whole frame's size. */
  readonly frame: { readonly width: number; readonly height: number }
  /** The region of it the preview was made from: the whole frame when none was asked for. */
  readonly region: {
    readonly x: number
    readonly y: number
    readonly width: number
    readonly height: number
  }
}

/** A frame's header. Its times are numbers: nanoseconds and microseconds stay exact below 2⁵³. */
export interface FrameHeader {
  /** Its sequence number, the camera's, which the page acknowledges once it has drawn it. */
  readonly sequence: number
  /** Its exposure's start and end, ns on the instrument's monotonic clock. */
  readonly exposureStart: number
  readonly exposureEnd: number
  /** Its exposure's end, and when it was sent, µs since the Unix epoch. */
  readonly exposureEndUtc: number
  readonly sentUtc: number
  /** The preview's size, pixels. */
  readonly width: number
  readonly height: number
  /** The JPEG's quality, 1 to 100. */
  readonly quality: number
  /** Whether a slow link lowered it. */
  readonly lowered: boolean
  /**
   * The last frame acknowledged before this one was sent: from its exposure's end to its
   * acknowledgement, ms, on the service's clock. Undefined before any, or in the first header.
   */
  readonly latency: number | undefined
  /** What it shows; undefined from a header that doesn't say. */
  readonly shown: FrameShown | undefined
}

/** A frame: its header, and its JPEG, a view into the message. */
export interface PreviewFrame {
  readonly header: FrameHeader
  readonly jpeg: Uint8Array<ArrayBuffer>
}

/** A message that isn't a preview frame this app can read. */
export class FrameError extends Error {
  override readonly name = 'FrameError'
}

/** Reads `message` as a frame; a `FrameError` says why it isn't one. */
export function readFrame(message: ArrayBuffer): PreviewFrame {
  if (message.byteLength < FIRST_HEADER) {
    throw new FrameError(`a message of ${message.byteLength} bytes is shorter than a header`)
  }
  const view = new DataView(message)
  const magic = String.fromCharCode(...new Uint8Array(message, 0, 4))
  if (magic !== MAGIC) {
    throw new FrameError(`a message that isn't a preview frame: it starts ${JSON.stringify(magic)}`)
  }
  const length = view.getUint16(4, true)
  if (length < FIRST_HEADER || length > message.byteLength) {
    throw new FrameError(`a header whose length, ${length}, isn't within its message`)
  }
  const format = view.getUint16(6, true)
  if (format !== JPEG) throw new FrameError(`a frame whose format, ${format}, isn't a JPEG`)
  const u32 = (at: number) => view.getUint32(at, true)
  const u64 = (at: number) => Number(view.getBigUint64(at, true))
  const payload = u32(60)
  if (length + payload > message.byteLength) {
    throw new FrameError(`a JPEG of ${payload} bytes that runs past its message's end`)
  }
  const latency = length >= LATENCY_HEADER ? u32(64) : NO_LATENCY
  // A frame of no size says nothing is known of what it shows.
  const shown =
    length >= HEADER && u32(72) > 0 && u32(76) > 0
      ? {
          frame: { width: u32(72), height: u32(76) },
          region: { x: u32(80), y: u32(84), width: u32(88), height: u32(92) },
        }
      : undefined
  return {
    header: {
      sequence: u64(8),
      exposureStart: u64(16),
      exposureEnd: u64(24),
      exposureEndUtc: u64(32),
      sentUtc: u64(40),
      width: u32(48),
      height: u32(52),
      quality: view.getUint8(56),
      lowered: (view.getUint8(57) & 1) === 1,
      latency: latency === NO_LATENCY ? undefined : latency / 1000,
      shown,
    },
    jpeg: new Uint8Array(message, length, payload),
  }
}
