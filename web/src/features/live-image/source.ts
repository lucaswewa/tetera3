/**
 * Where a live image's frames come from: a Thing's binary WebSocket, the preview protocol of
 * ADR-0023, if its description has one; else its MJPEG stream. A live image may be told to take
 * one alone. The Thing is the instrument's `preview` unless it is told another (ADR-0021).
 */
import { consume, type Client, type ThingDescription } from '../../api'
import { BINARY, MJPEG, findLink, linkNames } from '../../api/td'

/** The Thing whose streams a live image shows unless told: the instrument's (ADR-0021). */
export const PREVIEW = 'preview'

/** The MJPEG stream a live image shows unless told: the full one, as OpenFlexure names it. */
export const MJPEG_STREAM = 'mjpeg_stream'

/** The WebSocket if the Thing has one, else MJPEG; or one of them alone. */
export type LiveSource = 'auto' | 'socket' | 'mjpeg'

/** A stream found: its kind, and its URL. */
export interface StreamAt {
  readonly kind: 'socket' | 'mjpeg'
  readonly url: URL
}

/** Which stream to look for. */
export interface StreamChoice {
  readonly source: LiveSource
  /** The MJPEG stream's name. */
  readonly stream: string
  /** The WebSocket's name: the Thing's first if none. */
  readonly socket?: string | undefined
}

/** The names of the binary WebSockets `td` describes, in its order. */
export function socketNames(td: ThingDescription): string[] {
  return linkNames(td, BINARY).filter(
    (name) => findLink(td, BINARY, name, { subprotocol: 'websocket' }) !== undefined,
  )
}

/** The stream of Thing `thing`, described by `td`, that `choice` asks for: none if it has none. */
export function streamAt(
  client: Client,
  thing: string,
  td: ThingDescription | undefined,
  choice: StreamChoice,
): StreamAt | undefined {
  if (td === undefined) return undefined
  const consumed = consume(client, thing, td)
  if (choice.source !== 'mjpeg') {
    const name = choice.socket ?? socketNames(td)[0]
    if (name !== undefined && socketNames(td).includes(name)) {
      return { kind: 'socket', url: consumed.binaryUrl(name) }
    }
    if (choice.source === 'socket') return undefined
  }
  if (findLink(td, MJPEG, choice.stream) === undefined) return undefined
  return { kind: 'mjpeg', url: consumed.streamUrl(choice.stream) }
}
