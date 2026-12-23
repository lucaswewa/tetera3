// Zooming and panning a picture in its box (P1.27): all of it shown, as large as fits; the point
// zoomed about kept over the same place; the scale held between all of it and the most; and the
// picture held at its edges as it is panned, or as its box changes.
import { describe, expect, it } from 'vitest'
import {
  MOST_OF_ALL,
  MOST_PIXELS,
  ZOOM_STEP,
  fitScale,
  fitted,
  kept,
  pannedBy,
  resized,
  scales,
  showsAll,
  zoomed,
  zoomedAt,
  type Point,
  type View,
} from './zoom'

const box = { width: 800, height: 600 }
const picture = { width: 1600, height: 600 }

/** Where the picture's point `p` is drawn in the box. */
const drawnAt = (view: View, p: Point): Point => ({
  x: view.x + p.x * view.scale,
  y: view.y + p.y * view.scale,
})
/** The picture's point under `at` in the box. */
const under = (view: View, at: Point): Point => ({
  x: (at.x - view.x) / view.scale,
  y: (at.y - view.y) / view.scale,
})

describe('a picture in its box', () => {
  it('is shown all, as large as fits, centred', () => {
    expect(fitScale(box, picture)).toBe(0.5)
    expect(fitted(box, picture)).toEqual({ scale: 0.5, x: 0, y: 150 })
    expect(fitted(box, { width: 100, height: 100 })).toEqual({ scale: 6, x: 100, y: 0 })
    expect(showsAll(fitted(box, picture), box, picture)).toBe(true)
  })

  it('is drawn at a scale of 1 while either size is empty', () => {
    expect(fitScale({ width: 0, height: 0 }, picture)).toBe(1)
    expect(fitScale(box, { width: 0, height: 10 })).toBe(1)
  })

  it('zooms in as far as 16 times all of it, or 8 CSS pixels to its pixel', () => {
    expect(scales(box, picture)).toEqual({ least: 0.5, most: 0.5 * MOST_OF_ALL })
    // A small picture shown all is large already: its most is 16 times that.
    expect(scales(box, { width: 10, height: 10 }).most).toBe(60 * MOST_OF_ALL)
    // A large one may be zoomed in to 8 CSS pixels to each of its own.
    expect(scales(box, { width: 80_000, height: 60_000 }).most).toBe(MOST_PIXELS)
    let view = fitted(box, picture)
    for (let i = 0; i < 40; i += 1) view = zoomed(view, box, picture, ZOOM_STEP)
    expect(view.scale).toBe(8)
    for (let i = 0; i < 40; i += 1) view = zoomed(view, box, picture, 1 / ZOOM_STEP)
    expect(view).toEqual(fitted(box, picture))
  })

  it('keeps the point zoomed about under the pointer', () => {
    const at = { x: 600, y: 300 }
    const before = fitted(box, picture)
    const point = under(before, at)
    const after = zoomedAt(before, box, picture, at, ZOOM_STEP ** 2)
    expect(after.scale).toBeCloseTo(1.125)
    const now = drawnAt(after, point)
    expect(now.x).toBeCloseTo(at.x)
    expect(now.y).toBeCloseTo(at.y)
    // Smaller than the box down it, it stays centred that way.
    const less = zoomedAt(before, box, picture, { x: 600, y: 200 }, ZOOM_STEP)
    expect(less.scale).toBeCloseTo(0.75)
    expect(less.y).toBeCloseTo((600 - 600 * 0.75) / 2)
    expect(drawnAt(less, under(before, { x: 600, y: 200 })).x).toBeCloseTo(600)
  })

  it('holds its edges as it is zoomed at a corner, leaving no gap', () => {
    const view = zoomedAt(fitted(box, picture), box, picture, { x: 0, y: 0 }, 4)
    expect(view.scale).toBe(2)
    expect(view.x).toBe(0)
    expect(view.y).toBe(0)
  })

  it('pans as far as its edges let it, and stays centred where it is smaller than the box', () => {
    const shown = fitted(box, picture)
    // Shown all, it is as wide as the box and smaller down it: it doesn't move.
    expect(pannedBy(shown, box, picture, 100, 100)).toEqual(shown)
    const zoomedIn = zoomed(shown, box, picture, 2)
    expect(zoomedIn.scale).toBe(1)
    expect(pannedBy(zoomedIn, box, picture, 10_000, 0).x).toBe(0)
    expect(pannedBy(zoomedIn, box, picture, -10_000, 0).x).toBe(800 - 1600)
    expect(pannedBy(zoomedIn, box, picture, -50, 0).x).toBe(zoomedIn.x - 50)
    // Its height drawn is the box's: it stays where it is down it.
    expect(pannedBy(zoomedIn, box, picture, 0, 40).y).toBe(0)
  })

  it('holds any view within its bounds', () => {
    expect(kept({ scale: 100, x: 5, y: 5 }, box, picture)).toEqual({ scale: 8, x: 0, y: 0 })
    expect(kept({ scale: 0.01, x: 5, y: 5 }, box, picture)).toEqual(fitted(box, picture))
  })

  it('still shows all of it as its box changes, or keeps the centre where it was', () => {
    const wider = { width: 1000, height: 600 }
    expect(resized(fitted(box, picture), box, wider, picture)).toEqual(fitted(wider, picture))
    expect(resized({ scale: 1, x: 0, y: 0 }, { width: 0, height: 0 }, box, picture)).toEqual(
      fitted(box, picture),
    )
    const view = pannedBy(zoomed(fitted(box, picture), box, picture, 2), box, picture, -200, 0)
    const centre = under(view, { x: 400, y: 300 })
    const after = resized(view, box, wider, picture)
    expect(after.scale).toBe(view.scale)
    const now = under(after, { x: 500, y: 300 })
    expect(now.x).toBeCloseTo(centre.x)
    expect(now.y).toBeCloseTo(centre.y)
  })
})
