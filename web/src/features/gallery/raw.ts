/**
 * A frame drawn from its raw pixels (P1.27), for a frame its workflow gave no preview: P1.19
 * serves them as the store keeps them, `frames/{index}`, in the dataset's shape (ADR-0010). Rows
 * come straight after each other, with nothing between them, and 16-bit samples are
 * little-endian (`tetera-data-api`'s `FrameShape`).
 */
import type { OutputOf } from '../../api'

/** A dataset's frames' shape: their pixel format and size. */
export type FrameShape = NonNullable<OutputOf<'gallery', 'details'>['dataset']['shape']>

/** A pixel format, as a shape has it. */
export type PixelFormat = FrameShape['format']

/** The formats whose samples are 16 bits. */
const WIDE: readonly string[] = ['mono16', 'bayer16', 'rgb16']

/** The bytes one pixel of `format` takes, or none for a format no dataset holds. */
export function pixelBytes(format: PixelFormat): number | undefined {
  switch (format.kind) {
    case 'mono8':
    case 'bayer8':
      return 1
    case 'mono16':
    case 'bayer16':
      return 2
    case 'rgb8':
      return 3
    case 'rgb16':
      return 6
    default:
      return undefined
  }
}

/** The bytes one packed frame of `shape` takes, or none for a format no dataset holds. */
export function frameBytes(shape: FrameShape): number | undefined {
  const each = pixelBytes(shape.format)
  return each === undefined ? undefined : each * shape.width * shape.height
}

/** A sample of `bits` bits as 8: its top 8. */
function eight(value: number, bits: number): number {
  return bits >= 8 ? value >> (bits - 8) : (value << (8 - bits)) & 0xff
}

/** Place `at` of a mosaic `size` long, or the place of its colour before it, past the edge. */
function within(at: number, size: number): number {
  if (at < size) return at
  return at - 2 >= 0 ? at - 2 : size - 1
}

/** A 2 × 2 tile's places, from its top left corner, in a Bayer pattern's order. */
const TILE = [
  [0, 0],
  [1, 0],
  [0, 1],
  [1, 1],
] as const

/**
 * The frame's pixels as 8-bit RGBA, to draw: grey as grey; RGB as it is; a sample of 16 bits as
 * the top 8 of those its sensor gives; and a Bayer mosaic as each 2 × 2 tile's own colours, its
 * two greens averaged, over the whole tile, a tile cut short by an odd edge taking the colours it
 * lacks from the tile before it. Throws for bytes too few for the shape, and for a
 * format no dataset holds.
 */
export function toRgba(bytes: Uint8Array, shape: FrameShape): Uint8ClampedArray {
  const { format, width, height } = shape
  const needed = frameBytes(shape)
  if (needed === undefined) throw new Error(`a frame of ${format.kind} can’t be drawn`)
  if (bytes.length < needed) {
    throw new Error(
      `a ${width} × ${height} ${format.kind} frame takes ${needed} bytes, not ${bytes.length}`,
    )
  }
  const bits = 'significant_bits' in format ? format.significant_bits : 16
  const wide = WIDE.includes(format.kind)
  /** Sample `n` of the frame, as 8 bits. */
  const sample = (n: number) =>
    wide ? eight((bytes[2 * n] ?? 0) | ((bytes[2 * n + 1] ?? 0) << 8), bits) : (bytes[n] ?? 0)
  const rgba = new Uint8ClampedArray(width * height * 4).fill(255)
  const put = (pixel: number, r: number, g: number, b: number) => {
    rgba[4 * pixel] = r
    rgba[4 * pixel + 1] = g
    rgba[4 * pixel + 2] = b
  }
  const pixels = width * height
  if (format.kind === 'mono8' || format.kind === 'mono16') {
    for (let n = 0; n < pixels; n += 1) put(n, sample(n), sample(n), sample(n))
  } else if (format.kind === 'rgb8' || format.kind === 'rgb16') {
    for (let n = 0; n < pixels; n += 1) put(n, sample(3 * n), sample(3 * n + 1), sample(3 * n + 2))
  } else if (format.kind === 'bayer8' || format.kind === 'bayer16') {
    for (let ty = 0; ty < height; ty += 2) {
      for (let tx = 0; tx < width; tx += 2) {
        // An odd edge's tile is cut short: each place it lacks is read from the tile before,
        // whose place of the same colour it is, or from the edge, if there is no tile before.
        let [r, g, b, greens] = [0, 0, 0, 0]
        TILE.forEach(([dx, dy], i) => {
          const v = sample(within(ty + dy, height) * width + within(tx + dx, width))
          const colour = format.pattern[i]
          if (colour === 'R') r = v
          else if (colour === 'B') b = v
          else {
            g += v
            greens += 1
          }
        })
        const green = Math.round(g / greens)
        for (const [dx, dy] of TILE) {
          const [x, y] = [tx + dx, ty + dy]
          if (x < width && y < height) put(y * width + x, r, green, b)
        }
      }
    }
  }
  return rgba
}
