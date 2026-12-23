// A frame drawn from its raw pixels (P1.27): grey, RGB and Bayer mosaics, of 8 and 16 bits, little-
// endian, as the store keeps them; a sensor's significant bits; an odd edge's tiles; and bytes
// too few, or a format no dataset holds, refused.
import { describe, expect, it } from 'vitest'
import { frameBytes, pixelBytes, toRgba, type FrameShape, type PixelFormat } from './raw'

/** The RGB of each pixel of `rgba`, dropping alpha, which must be 255. */
function rgb(rgba: Uint8ClampedArray): number[][] {
  const pixels: number[][] = []
  for (let i = 0; i < rgba.length; i += 4) {
    expect(rgba[i + 3]).toBe(255)
    pixels.push([rgba[i] ?? -1, rgba[i + 1] ?? -1, rgba[i + 2] ?? -1])
  }
  return pixels
}

const shape = (format: PixelFormat, width: number, height: number): FrameShape => ({
  format,
  width,
  height,
})

/** 16-bit samples, little-endian. */
const wide = (...samples: number[]) =>
  Uint8Array.from(samples.flatMap((sample) => [sample & 0xff, sample >> 8]))

describe('a frame’s raw pixels', () => {
  it('take the bytes their format says', () => {
    expect(pixelBytes({ kind: 'mono8' })).toBe(1)
    expect(pixelBytes({ kind: 'bayer8', pattern: 'RGGB' })).toBe(1)
    expect(pixelBytes({ kind: 'mono16', significant_bits: 12 })).toBe(2)
    expect(pixelBytes({ kind: 'bayer16', pattern: 'BGGR', significant_bits: 10 })).toBe(2)
    expect(pixelBytes({ kind: 'rgb8' })).toBe(3)
    expect(pixelBytes({ kind: 'rgb16' })).toBe(6)
    expect(pixelBytes({ kind: 'rgba8' })).toBeUndefined()
    expect(frameBytes(shape({ kind: 'rgb8' }, 4, 3))).toBe(36)
  })

  it('draw grey as grey, of 8 bits, or the top 8 of those the sensor gives', () => {
    expect(rgb(toRgba(Uint8Array.of(0, 128, 255), shape({ kind: 'mono8' }, 3, 1)))).toEqual([
      [0, 0, 0],
      [128, 128, 128],
      [255, 255, 255],
    ])
    const twelve = shape({ kind: 'mono16', significant_bits: 12 }, 3, 1)
    expect(rgb(toRgba(wide(0, 0x800, 0xfff), twelve))).toEqual([
      [0, 0, 0],
      [128, 128, 128],
      [255, 255, 255],
    ])
    // Fewer bits than 8 are raised to 8.
    const four = shape({ kind: 'mono16', significant_bits: 4 }, 1, 1)
    expect(rgb(toRgba(wide(0xf), four))).toEqual([[240, 240, 240]])
  })

  it('draw RGB as it is', () => {
    expect(rgb(toRgba(Uint8Array.of(1, 2, 3, 4, 5, 6), shape({ kind: 'rgb8' }, 2, 1)))).toEqual([
      [1, 2, 3],
      [4, 5, 6],
    ])
    expect(rgb(toRgba(wide(0x100, 0x200, 0xff00), shape({ kind: 'rgb16' }, 1, 1)))).toEqual([
      [1, 2, 255],
    ])
  })

  it('draw a Bayer mosaic as each tile’s colours, its greens averaged', () => {
    // R G / G B, then a tile of B G / G R.
    const rggb = shape({ kind: 'bayer8', pattern: 'RGGB' }, 4, 2)
    const bytes = Uint8Array.of(200, 10, 30, 40, 20, 50, 60, 70)
    expect(rgb(toRgba(bytes, rggb))).toEqual([
      [200, 15, 50],
      [200, 15, 50],
      [30, 50, 70],
      [30, 50, 70],
      [200, 15, 50],
      [200, 15, 50],
      [30, 50, 70],
      [30, 50, 70],
    ])
    const bggr = shape({ kind: 'bayer8', pattern: 'BGGR' }, 2, 2)
    expect(rgb(toRgba(Uint8Array.of(9, 4, 6, 1), bggr))[0]).toEqual([1, 5, 9])
    const grbg = shape({ kind: 'bayer8', pattern: 'GRBG' }, 2, 2)
    expect(rgb(toRgba(Uint8Array.of(4, 9, 1, 7), grbg))[0]).toEqual([9, 6, 1])
    const gbrg = shape({ kind: 'bayer8', pattern: 'GBRG' }, 2, 2)
    expect(rgb(toRgba(Uint8Array.of(4, 1, 9, 7), gbrg))[0]).toEqual([9, 6, 1])
  })

  it('draw a 16-bit mosaic from its significant bits, and an odd edge from the tile before', () => {
    // R G R / G B G: the second tile lacks its right-hand column, its G and B read from the first.
    const ten = shape({ kind: 'bayer16', pattern: 'RGGB', significant_bits: 10 }, 3, 2)
    const drawn = rgb(toRgba(wide(0x3ff, 0x200, 0x100, 0x080, 0x040, 0), ten))
    const [first, second] = [
      [255, 80, 16],
      [64, 64, 16],
    ]
    expect(drawn).toEqual([first, first, second, first, first, second])
    // A mosaic one pixel high has no row before: its tile is read from the edge.
    const row = shape({ kind: 'bayer8', pattern: 'RGGB' }, 2, 1)
    expect(rgb(toRgba(Uint8Array.of(100, 50), row))).toEqual([
      [100, 75, 50],
      [100, 75, 50],
    ])
  })

  it('refuses bytes too few for its shape, and a format no dataset holds', () => {
    expect(() => toRgba(Uint8Array.of(1, 2), shape({ kind: 'mono8' }, 3, 1))).toThrow(
      'a 3 × 1 mono8 frame takes 3 bytes, not 2',
    )
    expect(() => toRgba(Uint8Array.of(1), shape({ kind: 'planar_f32', planes: 1 }, 1, 1))).toThrow(
      'a frame of planar_f32 can’t be drawn',
    )
  })
})
