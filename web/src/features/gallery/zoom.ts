/**
 * Zooming and panning a picture in its box (P1.27), in place of microscope's OpenSeadragon, which
 * draws a deep-zoom picture alone (P4.09, `../viewer`). A view is where the picture is drawn: its
 * scale, and where its top left corner is in the box, in CSS pixels.
 *
 * - **Shown all,** the picture is as large as fits, centred.
 * - **Zoomed,** the point zoomed about stays over the same place in the picture, between all of it
 *   shown and 16 times that, or 8 CSS pixels to each of the picture's, whichever is more.
 * - **Panned,** it moves as far as its edges let it: each way it is centred where it is smaller
 *   than the box, and where it is larger it leaves no gap at either edge.
 */

/** A size, in CSS pixels or the picture's own. */
export interface Size {
  readonly width: number
  readonly height: number
}

/** A point in the box, in CSS pixels from its top left corner. */
export interface Point {
  readonly x: number
  readonly y: number
}

/** Where a picture is drawn in its box: its scale, and its top left corner's place in the box. */
export interface View {
  readonly scale: number
  readonly x: number
  readonly y: number
}

/** How much a button, a key or a double-click zooms in, or out. */
export const ZOOM_STEP = 1.5

/** The most it zooms in: this many times the scale that shows all of it… */
export const MOST_OF_ALL = 16

/** …or this many CSS pixels to each of the picture's, whichever is more. */
export const MOST_PIXELS = 8

/** Whether `size` has any room in it. */
const empty = (size: Size) => !(size.width > 0 && size.height > 0)

/** The scale at which all of `picture` shows in `box`: 1 if either is empty. */
export function fitScale(box: Size, picture: Size): number {
  if (empty(box) || empty(picture)) return 1
  return Math.min(box.width / picture.width, box.height / picture.height)
}

/** The scales `picture` may be drawn at in `box`: from all of it shown to zoomed in the most. */
export function scales(box: Size, picture: Size): { least: number; most: number } {
  const least = fitScale(box, picture)
  return { least, most: Math.max(least * MOST_OF_ALL, MOST_PIXELS) }
}

/** `view` held within its bounds: its scale between the least and the most, its edges kept. */
export function kept(view: View, box: Size, picture: Size): View {
  const { least, most } = scales(box, picture)
  const scale = Math.min(Math.max(view.scale, least), most)
  const along = (at: number, length: number, room: number) => {
    const drawn = length * scale
    return drawn <= room ? (room - drawn) / 2 : Math.min(0, Math.max(room - drawn, at))
  }
  return {
    scale,
    x: along(view.x, picture.width, box.width),
    y: along(view.y, picture.height, box.height),
  }
}

/** All of `picture` in `box`, as large as fits, centred. */
export function fitted(box: Size, picture: Size): View {
  return kept({ scale: fitScale(box, picture), x: 0, y: 0 }, box, picture)
}

/** Whether `view` shows all of `picture`. */
export function showsAll(view: View, box: Size, picture: Size): boolean {
  return Math.abs(view.scale - fitScale(box, picture)) <= 1e-9 * view.scale
}

/** `view` zoomed by `factor` about `at`, which stays over the same place in the picture. */
export function zoomedAt(view: View, box: Size, picture: Size, at: Point, factor: number): View {
  const { least, most } = scales(box, picture)
  const scale = Math.min(Math.max(view.scale * factor, least), most)
  const by = scale / view.scale
  const moved = { scale, x: at.x - (at.x - view.x) * by, y: at.y - (at.y - view.y) * by }
  return kept(moved, box, picture)
}

/** `view` zoomed by `factor` about the box's centre. */
export function zoomed(view: View, box: Size, picture: Size, factor: number): View {
  return zoomedAt(view, box, picture, { x: box.width / 2, y: box.height / 2 }, factor)
}

/** `view` moved by `dx` and `dy` CSS pixels, as far as its edges let it. */
export function pannedBy(view: View, box: Size, picture: Size, dx: number, dy: number): View {
  return kept({ ...view, x: view.x + dx, y: view.y + dy }, box, picture)
}

/**
 * `view` once its box has changed from `before` to `box`: all of the picture still, if all of it
 * was shown; else at the same scale, with the place that was at the box's centre still there.
 */
export function resized(view: View, before: Size, box: Size, picture: Size): View {
  if (empty(before) || showsAll(view, before, picture)) return fitted(box, picture)
  const centre = {
    x: (before.width / 2 - view.x) / view.scale,
    y: (before.height / 2 - view.y) / view.scale,
  }
  const moved = {
    scale: view.scale,
    x: box.width / 2 - centre.x * view.scale,
    y: box.height / 2 - centre.y * view.scale,
  }
  return kept(moved, box, picture)
}
