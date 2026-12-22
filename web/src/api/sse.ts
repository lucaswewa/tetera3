/**
 * Server-sent events, read from a `fetch` answer (ADR-0022): `EventSource` can't send a
 * header, and M2's token will be one.
 */

/** One server-sent event. */
export interface SseMessage {
  /** Its name: `message` unless the server named it, as teta-wot names a Thing's by affordance. */
  readonly event: string
  readonly data: string
  readonly id: string
}

/**
 * Parses a `text/event-stream`, as the HTML standard describes, from its text in chunks that
 * may split lines, or even a CRLF, anywhere. Comments (teta-wot's keep-alives) and events
 * without data are skipped.
 */
export async function* parseEventStream(chunks: AsyncIterable<string>): AsyncGenerator<SseMessage> {
  let buffer = ''
  let first = true
  let event = ''
  let data: string[] = []
  let id = ''

  /** Takes in one line, and returns the event it completes, if any. */
  function take(line: string): SseMessage | undefined {
    if (line === '') {
      const message =
        data.length > 0 ? { event: event || 'message', data: data.join('\n'), id } : undefined
      event = ''
      data = []
      return message
    }
    if (line.startsWith(':')) return undefined
    const colon = line.indexOf(':')
    const field = colon === -1 ? line : line.slice(0, colon)
    const value = colon === -1 ? '' : line.slice(colon + 1).replace(/^ /, '')
    if (field === 'data') data.push(value)
    else if (field === 'event') event = value
    else if (field === 'id' && !value.includes('\0')) id = value
    return undefined
  }

  for await (const chunk of chunks) {
    buffer += first ? chunk.replace(/^\uFEFF/, '') : chunk
    first = false
    // A trailing CR may be half of a CRLF: it is kept until the next chunk.
    const lines = buffer.split(/\r\n|\r(?!$)|\n/)
    buffer = lines.pop()!
    for (const line of lines) {
      const message = take(line)
      if (message) yield message
    }
  }
  // At the end, a kept CR did end a line.
  if (buffer.endsWith('\r')) {
    const message = take(buffer.slice(0, -1))
    if (message) yield message
  }
}

/**
 * A response's body in chunks of bytes. Left before its end, it is cancelled, so that its
 * connection is let go.
 */
export async function* byteChunks(body: ReadableStream<Uint8Array>): AsyncGenerator<Uint8Array> {
  const reader = body.getReader()
  let ended = false
  try {
    for (;;) {
      const { done, value } = await reader.read()
      if (done) {
        ended = true
        return
      }
      yield value
    }
  } finally {
    if (!ended) void reader.cancel().catch(() => undefined)
  }
}

/** A response's body as text, in chunks, its UTF-8 decoded across them. */
export async function* textChunks(body: ReadableStream<Uint8Array>): AsyncGenerator<string> {
  const decoder = new TextDecoder()
  for await (const chunk of byteChunks(body)) yield decoder.decode(chunk, { stream: true })
}
