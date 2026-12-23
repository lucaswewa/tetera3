/**
 * What the live image's end-to-end tests run in the page (web/e2e/features/live-image): the
 * fixture stream's frame, drawn and encoded as a JPEG by the browser itself. A test loads it from
 * the dev server; nothing the app imports imports it, so it isn't in the build.
 */

/** A cell on the fixture's slide: its centre and radius, pixels, and its nucleus's share of it. */
interface Cell {
  readonly x: number
  readonly y: number
  readonly radius: number
  readonly nucleus: number
}

/** The slide's cells, the same each time: from a seeded linear congruential generator. */
function cellsOf(width: number, height: number): Cell[] {
  let seed = 20_261_223
  const next = () => {
    seed = (seed * 1_103_515_245 + 12_345) % 2_147_483_648
    return seed / 2_147_483_648
  }
  const side = Math.min(width, height)
  return Array.from({ length: Math.round((width * height) / 24_000) }, () => ({
    x: next() * width,
    y: next() * height,
    radius: (0.04 + 0.035 * next()) * side,
    nucleus: 0.35 + 0.15 * next(),
  }))
}

/** 0 at `from`, 1 at `to`, smoothly between. */
function smooth(from: number, to: number, at: number): number {
  const t = Math.min(1, Math.max(0, (at - from) / (to - from)))
  return t * t * (3 - 2 * t)
}

/**
 * A JPEG of `width` by `height`, as base64: stained cells on a slide, their pixels computed, as
 * no colour is written outside the tokens (src/theme/colours.test.ts).
 */
export async function drawJpeg(width: number, height: number): Promise<string> {
  // The slide's glass, even, as it is out of focus: so that the baselines' images stay small.
  const pixels = new Float32Array(width * height * 3)
  for (let at = 0; at < width * height * 3; at += 3) pixels.set([236, 224, 234], at)
  // Each cell mixes its stain into the pixels it covers: its body, then its nucleus.
  const mix = (at: number, toward: readonly number[], share: number) => {
    for (let c = 0; c < 3; c++) {
      pixels[at + c] = pixels[at + c]! + (toward[c]! - pixels[at + c]!) * share
    }
  }
  for (const cell of cellsOf(width, height)) {
    const left = Math.max(0, Math.floor(cell.x - cell.radius))
    const right = Math.min(width - 1, Math.ceil(cell.x + cell.radius))
    const top = Math.max(0, Math.floor(cell.y - cell.radius))
    const bottom = Math.min(height - 1, Math.ceil(cell.y + cell.radius))
    for (let y = top; y <= bottom; y++) {
      for (let x = left; x <= right; x++) {
        const d = Math.hypot(x - cell.x, y - cell.y) / cell.radius
        if (d >= 1) continue
        const at = (y * width + x) * 3
        mix(at, [214, 150, 190], 0.75 * smooth(1, 0.85, d))
        mix(at, [118, 66, 150], smooth(cell.nucleus, cell.nucleus * 0.8, d))
      }
    }
  }
  const rgba = new Uint8ClampedArray(width * height * 4)
  for (let i = 0; i < width * height; i++) {
    rgba.set([pixels[i * 3]!, pixels[i * 3 + 1]!, pixels[i * 3 + 2]!, 255], i * 4)
  }
  const canvas = new OffscreenCanvas(width, height)
  const context = canvas.getContext('2d')
  if (context === null) throw new Error('the page has no 2D canvas')
  context.putImageData(new ImageData(rgba, width, height), 0, 0)
  const blob = await canvas.convertToBlob({ type: 'image/jpeg', quality: 0.9 })
  const bytes = new Uint8Array(await blob.arrayBuffer())
  let text = ''
  for (let at = 0; at < bytes.length; at += 0x8000) {
    text += String.fromCharCode(...bytes.subarray(at, at + 0x8000))
  }
  return btoa(text)
}
