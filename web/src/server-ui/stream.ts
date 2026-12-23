/**
 * Where a panel's small live stream comes from (ADR-0011's `stream`, and a button's progress
 * dialog). An element names a camera's Thing, `camera` unless it names another; the stream is
 * the Thing's small one, `lores_mjpeg_stream`, else its full one, `mjpeg_stream`. ADR-0021 puts
 * the instrument's streams on its `preview` Thing (P1.23), not on `camera`, so the instrument's
 * camera's stream is looked for there too.
 */
import type { Descriptions } from '../api'
import { MJPEG, findLink } from '../api/td'

/** The camera a stream shows unless it names another: the instrument's. */
export const CAMERA = 'camera'

/** The Thing that serves the instrument's camera's streams (ADR-0021). */
export const PREVIEW = 'preview'

/** The streams a small view shows, the first one a Thing has. */
export const STREAMS = ['lores_mjpeg_stream', 'mjpeg_stream'] as const

/** A stream: the Thing that serves it, and its name. */
export interface StreamAt {
  readonly thing: string
  readonly stream: string
}

/** Camera `camera`'s stream, as the descriptions have it: none until they do, or if none has. */
export function streamOf(
  descriptions: Descriptions | undefined,
  camera: string,
): StreamAt | undefined {
  const things = camera === CAMERA ? [camera, PREVIEW] : [camera]
  for (const thing of things) {
    const td = descriptions?.[thing]
    if (td === undefined) continue
    const stream = STREAMS.find((name) => findLink(td, MJPEG, name) !== undefined)
    if (stream !== undefined) return { thing, stream }
  }
  return undefined
}
