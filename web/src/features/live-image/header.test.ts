// A preview frame's header (ADR-0023, decision 16), ported from Tetera's
// `web/src/api/preview/header.test.ts`: each field, each length and a longer one, what the frame
// shows, and what isn't a frame refused, with why.
import { describe, expect, it } from 'vitest'
import { FrameError, readFrame } from './header'
import { frameBytes, header } from './testing'

const JPEG = Uint8Array.of(0xff, 0xd8, 9, 8, 7, 6, 0xff, 0xd9)

describe("a preview frame's header", () => {
  it('reads each field of a 96-byte header, and the JPEG after it', () => {
    const said = header({
      sequence: 469,
      exposureStart: 123_360_000_000,
      exposureEnd: 123_370_000_000,
      exposureEndUtc: 1_797_023_718_078_577,
      sentUtc: 1_797_023_718_499_583,
      width: 1920,
      height: 1280,
      quality: 60,
      lowered: true,
      latency: 373.447,
      shown: {
        frame: { width: 2736, height: 1824 },
        region: { x: 684, y: 457, width: 1368, height: 911 },
      },
    })
    const message = frameBytes({ ...said, jpeg: JPEG })
    const frame = readFrame(message)
    expect(frame.header).toEqual(said)
    expect([...frame.jpeg]).toEqual([...JPEG])
    expect(frame.jpeg.buffer, 'a view into the message, not a copy').toBe(message)
  })

  it('keeps a sequence number beyond 32 bits exact', () => {
    const sequence = 2 ** 40 + 7
    expect(readFrame(frameBytes({ sequence })).header.sequence).toBe(sequence)
  })

  it('reads the earlier headers, of 64 and 72 bytes, and skips what a longer one adds', () => {
    const shown = {
      frame: { width: 912, height: 608 },
      region: { x: 16, y: 8, width: 300, height: 200 },
    }
    const short = readFrame(frameBytes({ length: 64, latency: 12, shown, jpeg: JPEG }))
    expect([short.header.latency, short.header.shown]).toEqual([undefined, undefined])
    expect([...short.jpeg]).toEqual([...JPEG])
    const earlier = readFrame(frameBytes({ length: 72, latency: 12, shown, jpeg: JPEG }))
    expect([earlier.header.latency, earlier.header.shown]).toEqual([12, undefined])
    expect([...earlier.jpeg]).toEqual([...JPEG])
    // One of 80 bytes would hold the frame's size, but not the region: none is read.
    const partly = frameBytes({ length: 80, shown, jpeg: JPEG })
    new DataView(partly).setUint32(72, 912, true)
    new DataView(partly).setUint32(76, 608, true)
    expect(readFrame(partly).header.shown).toBeUndefined()
    const long = readFrame(frameBytes({ length: 104, latency: 12, sequence: 7, shown, jpeg: JPEG }))
    expect([long.header.sequence, long.header.latency, long.header.shown]).toEqual([7, 12, shown])
    expect([...long.jpeg]).toEqual([...JPEG])
  })

  it('says nothing of what a frame shows when the header gives it no size', () => {
    const frame = readFrame(frameBytes({ shown: undefined }))
    expect(frame.header.shown).toBeUndefined()
    const halfSaid = frameBytes({
      shown: {
        frame: { width: 912, height: 608 },
        region: { x: 0, y: 0, width: 912, height: 608 },
      },
    })
    new DataView(halfSaid).setUint32(76, 0, true)
    expect(readFrame(halfSaid).header.shown).toBeUndefined()
  })

  it('has no latency before any frame was acknowledged, and reads only the flag it knows', () => {
    const frame = readFrame(frameBytes({ latency: undefined, lowered: false }))
    expect(frame.header.latency).toBeUndefined()
    expect(frame.header.lowered).toBe(false)
    expect(readFrame(frameBytes({ flags: 0b10 })).header.lowered).toBe(false)
    expect(readFrame(frameBytes({ flags: 0b11 })).header.lowered).toBe(true)
  })

  it('takes the JPEG by its length, not all that follows', () => {
    const frame = readFrame(frameBytes({ jpeg: JPEG, payload: 5 }))
    expect([...frame.jpeg]).toEqual([...JPEG.slice(0, 5)])
  })

  it("refuses what isn't a frame it can read, and says why", () => {
    const refused = (message: ArrayBuffer) => {
      try {
        readFrame(message)
      } catch (e) {
        expect(e).toBeInstanceOf(FrameError)
        return (e as Error).message
      }
      throw new Error('read')
    }
    expect(refused(new ArrayBuffer(63))).toBe('a message of 63 bytes is shorter than a header')
    expect(refused(frameBytes({ magic: 'TPV2' }))).toBe(
      'a message that isn\'t a preview frame: it starts "TPV2"',
    )
    expect(refused(frameBytes({ format: 2 }))).toBe("a frame whose format, 2, isn't a JPEG")
    expect(refused(frameBytes({ length: 60, jpeg: new Uint8Array(8) }))).toBe(
      "a header whose length, 60, isn't within its message",
    )
    // A header of 96 bytes and a JPEG of 8: a header of 105 runs past the end.
    const long = frameBytes({ jpeg: JPEG })
    new DataView(long).setUint16(4, 105, true)
    expect(refused(long)).toBe("a header whose length, 105, isn't within its message")
    expect(refused(frameBytes({ jpeg: JPEG, payload: 9 }))).toBe(
      "a JPEG of 9 bytes that runs past its message's end",
    )
  })
})
