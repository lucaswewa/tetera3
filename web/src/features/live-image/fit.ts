/**
 * How the live image lies in its box: fitted, as large as fits, centred and letterboxed; or
 * filling it, as small as covers it, centred and cropped. Where a point in the box falls on the
 * image, and how large an image to ask the service for. Ported from microscope's
 * `web/src/live/contain.ts`, which knew the fitted image alone.
 */

/** Fitted in its box, letterboxed; or filling it, cropped. */
export type Fit = 'fit' | 'fill'

/** The ways the image lies in its box. */
export const FITS: readonly Fit[] = ['fit', 'fill']

/** A width and a height, in any unit. */
export interface Size {
  readonly width: number
  readonly height: number
}

/** A point, or a displacement: rightwards and downwards. */
export interface Point {
  readonly x: number
  readonly y: number
}

/** The scale an image of `image` is drawn at in a box of `box`. */
export function scaleOf(box: Size, image: Size, fit: Fit): number {
  const across = box.width / image.width
  const down = box.height / image.height
  return fit === 'fit' ? Math.min(across, down) : Math.max(across, down)
}

/**
 * Where `point`, from the top left of a box of `box`, falls on an image of `image` lying in it
 * as `fit` says: from the image's centre, as shares of its width and height, so that its edges
 * are at ±0.5. Undefined where the image isn't: on the letterboxing, or outside the box.
 */
export function pointOn(point: Point, box: Size, image: Size, fit: Fit): Point | undefined {
  if (point.x < 0 || point.y < 0 || point.x > box.width || point.y > box.height) return undefined
  const scale = scaleOf(box, image, fit)
  const x = (point.x - box.width / 2) / (image.width * scale)
  const y = (point.y - box.height / 2) / (image.height * scale)
  return Math.abs(x) <= 0.5 && Math.abs(y) <= 0.5 ? { x, y } : undefined
}

/** The least and the most a preview's viewport may be each way, pixels (ADR-0023). */
export const VIEWPORT = { least: 16, most: 8_192 } as const

/** The step a viewport asked for is rounded up to, pixels: so that a box being resized doesn't
 * have the service plan its preview again at each pixel. */
export const VIEWPORT_STEP = 32

/**
 * The viewport to ask the service for, device pixels, for a box of `box` CSS pixels at `ratio`
 * device pixels to each: the box itself, for a fitted image. A filled image is larger than its
 * box, so once its shape is known from `image`, the viewport is what covers the box at its
 * shape: the service fits the frame within the viewport. Each way rounded up to a step, and kept
 * within what the service takes.
 */
export function viewportFor(box: Size, ratio: number, fit: Fit, image?: Size): Size {
  const wanted = fit === 'fill' && image !== undefined ? covering(box, image) : box
  const side = (length: number) => {
    const stepped = Math.ceil((length * ratio) / VIEWPORT_STEP) * VIEWPORT_STEP
    return Math.min(VIEWPORT.most, Math.max(VIEWPORT.least, stepped))
  }
  return { width: side(wanted.width), height: side(wanted.height) }
}

/** An image of `image`'s shape that just covers `box`. */
function covering(box: Size, image: Size): Size {
  const scale = scaleOf(box, image, 'fill')
  return { width: image.width * scale, height: image.height * scale }
}
