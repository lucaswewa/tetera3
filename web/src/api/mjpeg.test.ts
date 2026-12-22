// @vitest-environment node
// The MJPEG reader (ADR-0022): parts split anywhere between chunks, boundaries included, after
// microscope's tests, and a long run of frames of many sizes in chunks of many sizes.
import { describe, expect, it } from 'vitest'
import { multipartBoundary, parseMultipart } from './mjpeg'
import { jpeg, mjpegPart } from './testing'

const encoder = new TextEncoder()

const bytes = (...parts: (string | Uint8Array)[]) => {
  const encoded = parts.map((part) => (typeof part === 'string' ? encoder.encode(part) : part))
  const all = new Uint8Array(encoded.reduce((length, part) => length + part.length, 0))
  let offset = 0
  for (const part of encoded) {
    all.set(part, offset)
    offset += part.length
  }
  return all
}

async function parse(...chunks: Uint8Array[]): Promise<number[][]> {
  async function* source() {
    yield* chunks
  }
  const parts: number[][] = []
  for await (const part of parseMultipart(source(), 'frame')) parts.push([...part])
  return parts
}

/** A JPEG of `length` bytes, its body a run that never holds the end-of-image marker. */
function bigJpeg(length: number, seed: number): Uint8Array {
  const frame = new Uint8Array(Math.max(length, 4))
  frame.set([0xff, 0xd8])
  for (let i = 2; i < frame.length - 2; i++) frame[i] = (seed * 31 + i * 7) % 0xfe
  frame.set([0xff, 0xd9], frame.length - 2)
  return frame
}

/** A small, seeded generator of numbers in [0, 1), so a failure can be run again. */
function random(seed: number): () => number {
  let state = seed
  return () => {
    state = (state * 1_103_515_245 + 12_345) % 2_147_483_648
    return state / 2_147_483_648
  }
}

describe('parseMultipart', () => {
  it('reads each part, skipping anything before the first boundary', async () => {
    const stream = bytes('preamble\r\n', mjpegPart(jpeg(1)), mjpegPart(jpeg(2)))
    expect(await parse(stream)).toEqual([[...jpeg(1)], [...jpeg(2)]])
  })

  it('reads parts split anywhere between chunks, even within a boundary', async () => {
    const stream = bytes(
      mjpegPart(jpeg(1)),
      '--frame\r\nContent-Type: text/plain\r\n\r\nnot a JPEG\r\n',
      mjpegPart(jpeg(2)),
      '--frame--\r\n',
    )
    const expected = [[...jpeg(1)], [...encoder.encode('not a JPEG')], [...jpeg(2)]]
    expect(await parse(stream)).toEqual(expected)
    for (let i = 1; i < stream.length; i++) {
      expect(await parse(stream.slice(0, i), stream.slice(i))).toEqual(expected)
    }
    for (let i = 1; i < stream.length; i++) {
      for (let j = i + 1; j < stream.length; j += 7) {
        const chunks = [stream.slice(0, i), stream.slice(i, j), stream.slice(j)]
        expect(await parse(...chunks)).toEqual(expected)
      }
    }
    expect(await parse(...[...stream].map((byte) => Uint8Array.of(byte)))).toEqual(expected)
  })

  it('honours Content-Length, even when the body looks like a boundary', async () => {
    const body = 'a\r\n--frame\r\nb'
    const stream = bytes(`--frame\r\nContent-Length: ${body.length}\r\n\r\n${body}\r\n--frame--`)
    expect(await parse(stream)).toEqual([[...encoder.encode(body)]])
  })

  it('reads a part with no headers, and stops at the closing boundary', async () => {
    const stream = bytes('--frame\r\n\r\nbare\r\n--frame--\r\n', mjpegPart(jpeg(3)))
    expect(await parse(stream)).toEqual([[...encoder.encode('bare')]])
  })

  it('hands on a JPEG as soon as it ends, without waiting for the next boundary', async () => {
    let more!: (chunk: Uint8Array) => void
    let asked = 0
    async function* source() {
      yield bytes(mjpegPart(jpeg(1)), '--frame\r\nContent-Type: image/jpeg\r\n\r\n')
      yield jpeg(2).slice(0, 5)
      // Asked for more: the parser has read the first five bytes of the second JPEG.
      asked += 1
      yield await new Promise<Uint8Array>((resolve) => (more = resolve))
    }
    const parts = parseMultipart(source(), 'frame')
    expect([...(await parts.next()).value!]).toEqual([...jpeg(1)])
    // The second JPEG is incomplete: nothing comes until its last bytes do.
    let second: number[] | undefined
    const next = parts.next().then((result) => (second = [...result.value!]))
    while (asked === 0) await Promise.resolve()
    expect(second).toBeUndefined()
    more(jpeg(2).slice(5))
    await next
    expect(second).toEqual([...jpeg(2)])
  })

  it('reads a long run of frames of many sizes, in chunks of many sizes', async () => {
    const next = random(7)
    const frames = Array.from({ length: 60 }, (_, i) => bigJpeg(Math.floor(next() * 40_000), i))
    const stream = bytes(...frames.map((frame) => mjpegPart(frame)))
    const chunks: Uint8Array[] = []
    for (let at = 0; at < stream.length;) {
      const size = 1 + Math.floor(next() * (next() < 0.5 ? 64 : 16_384))
      chunks.push(stream.slice(at, at + size))
      at += size
    }
    const parts = await parse(...chunks)
    expect(parts.length).toBe(frames.length)
    parts.forEach((part, i) => expect(part).toEqual([...frames[i]!]))
  })
})

describe('multipartBoundary', () => {
  it('reads the boundary of a multipart/x-mixed-replace type', () => {
    expect(multipartBoundary('multipart/x-mixed-replace; boundary=frame')).toBe('frame')
    expect(multipartBoundary('Multipart/X-Mixed-Replace;charset=x; BOUNDARY="a=b"')).toBe('a=b')
    expect(multipartBoundary('multipart/x-mixed-replace')).toBeUndefined()
    expect(multipartBoundary('image/jpeg; boundary=frame')).toBeUndefined()
    expect(multipartBoundary(null)).toBeUndefined()
  })
})
