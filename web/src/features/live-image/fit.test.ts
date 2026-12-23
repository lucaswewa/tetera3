// How the live image lies in its box, after microscope's `web/tests/unit/live/contain.spec.ts`:
// a point placed on a fitted image, letterboxed either way, and on a filled one, cropped; and the
// viewport asked for, at the screen's pixels, stepped and kept within what the service takes.
import { describe, expect, it } from 'vitest'
import { VIEWPORT, VIEWPORT_STEP, pointOn, scaleOf, viewportFor, type Point } from './fit'

const image = { width: 800, height: 600 }

describe('a point on the image', () => {
  it('is placed on a fitted image letterboxed above and below', () => {
    // Drawn 1000 × 750, from y 125 to 875.
    const box = { width: 1000, height: 1000 }
    expect(pointOn({ x: 500, y: 500 }, box, image, 'fit')).toEqual({ x: 0, y: 0 })
    expect(pointOn({ x: 750, y: 125 }, box, image, 'fit')).toEqual({ x: 0.25, y: -0.5 })
    expect(pointOn({ x: 500, y: 100 }, box, image, 'fit')).toBeUndefined()
  })

  it('is placed on a fitted image letterboxed left and right', () => {
    // Drawn 400 × 300, from x 300 to 700.
    const box = { width: 1000, height: 300 }
    expect(pointOn({ x: 300, y: 225 }, box, image, 'fit')).toEqual({ x: -0.5, y: 0.25 })
    expect(pointOn({ x: 710, y: 150 }, box, image, 'fit')).toBeUndefined()
  })

  it('is placed anywhere in the box on a filled image, which is cropped', () => {
    // Drawn 1333⅓ × 1000, from x −166⅔ to 1166⅔.
    const box = { width: 1000, height: 1000 }
    const near = (point: Point, x: number, y: number) => {
      const found = pointOn(point, box, image, 'fill')
      expect(found?.x, JSON.stringify(point)).toBeCloseTo(x, 12)
      expect(found?.y, JSON.stringify(point)).toBeCloseTo(y, 12)
    }
    near({ x: 500, y: 500 }, 0, 0)
    near({ x: 1000, y: 0 }, 0.375, -0.5)
    near({ x: 0, y: 1000 }, -0.375, 0.5)
  })

  it('is nowhere outside the box', () => {
    const box = { width: 1000, height: 1000 }
    for (const point of [
      { x: -1, y: 500 },
      { x: 1001, y: 500 },
      { x: 500, y: -1 },
      { x: 500, y: 1001 },
    ]) {
      expect(pointOn(point, box, image, 'fill'), JSON.stringify(point)).toBeUndefined()
    }
  })
})

describe('the scale of the image', () => {
  it('is the less of the two ways when fitted, and the greater when filled', () => {
    const box = { width: 1000, height: 300 }
    expect(scaleOf(box, image, 'fit')).toBe(0.5)
    expect(scaleOf(box, image, 'fill')).toBe(1.25)
  })
})

describe('the viewport asked for', () => {
  it('is the box at the screen’s pixels, rounded up to a step each way', () => {
    expect(VIEWPORT_STEP).toBe(32)
    expect(viewportFor({ width: 1000, height: 700 }, 1, 'fit')).toEqual({
      width: 1024,
      height: 704,
    })
    expect(viewportFor({ width: 1000, height: 700 }, 2, 'fit')).toEqual({
      width: 2016,
      height: 1408,
    })
    expect(viewportFor({ width: 1000, height: 700 }, 1.5, 'fit')).toEqual({
      width: 1504,
      height: 1056,
    })
  })

  it('is the same for a box resized by a pixel within a step', () => {
    const asked = viewportFor({ width: 993, height: 673 }, 1, 'fit')
    for (const width of [994, 1000, 1024]) {
      expect(viewportFor({ width, height: 673 }, 1, 'fit'), String(width)).toEqual(asked)
    }
  })

  it('covers the box at the image’s shape when it fills it, once the shape is known', () => {
    const box = { width: 1000, height: 1000 }
    expect(viewportFor(box, 1, 'fill')).toEqual({ width: 1024, height: 1024 })
    // 1333⅓ × 1000, stepped.
    expect(viewportFor(box, 1, 'fill', image)).toEqual({ width: 1344, height: 1024 })
    expect(viewportFor(box, 1, 'fit', image), 'fitted, the box alone').toEqual({
      width: 1024,
      height: 1024,
    })
  })

  it('is kept within what the service takes, however small or large the box', () => {
    expect(VIEWPORT).toEqual({ least: 16, most: 8192 })
    expect(viewportFor({ width: 0, height: 0 }, 1, 'fit')).toEqual({ width: 16, height: 16 })
    expect(viewportFor({ width: 6000, height: 3000 }, 2, 'fit')).toEqual({
      width: 8192,
      height: 6016,
    })
  })
})
