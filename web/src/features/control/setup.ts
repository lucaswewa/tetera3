/**
 * The camera as it is set now (P3.10), as the double-click holds the mapping's record against it
 * (ADR-0039, 4; ADR-0041, 7): its model, serial number and modes, from its capabilities; its mode,
 * pixel format, binning and region, as it is configured; the size of its frames, which those make;
 * and the objective in place. Pure: the tab reads the camera and the objective.
 *
 * The camera serves its configuration only as it changes, in its `configured` event, so the tab
 * knows it once the camera has told one while the tab is shown. Until then its format, binning and
 * region are taken as the record's: the double-click then holds for the camera's model, serial
 * number, mode and objective, which are read.
 */
import type { Binning, PixelFormat, Region, Setup } from './mapping'

/** A mode of the camera: its ID, and the size of its frames. */
export interface Mode {
  readonly id: number
  readonly width: number
  readonly height: number
}

/** The camera, as its capabilities describe it. */
export interface Camera {
  readonly model: string
  readonly serial?: string | null | undefined
  readonly modes: readonly Mode[]
}

/** A configuration of the camera, as its `configured` event tells it, as far as a setup reads. */
export interface Configured {
  readonly mode: number
  readonly format: PixelFormat
  readonly binning: Binning
  readonly roi?: Region | null | undefined
}

/**
 * The camera set up now: `camera` in `mode`, configured as `configured` says if that is known and
 * of that mode, and else in `then`'s format, binning and region; through `objective`. Undefined
 * where the mode isn't one of the camera's, or the region doesn't lie in it.
 */
export function setupNow(
  camera: Camera,
  mode: number,
  configured: Configured | undefined,
  objective: string | null,
  then: Setup,
): Setup | undefined {
  const known = configured?.mode === mode ? configured : undefined
  const format = known?.format ?? then.format
  const binning = known?.binning ?? then.binning
  const roi = known === undefined ? then.roi : (known.roi ?? null)
  const size = frameSize(camera, mode, roi, binning, format)
  if (size === undefined) return undefined
  return {
    camera: camera.model,
    serial: camera.serial ?? null,
    mode,
    format,
    binning,
    roi,
    width: size.width,
    height: size.height,
    objective,
  }
}

/**
 * The size of the frames of `camera` in `mode`, cut to `roi` and binned by `binning`, as
 * tetera-hal's `CameraCapabilities::layout` makes it: whole bins only, and for a Bayer mosaic an
 * even size, so that its tiles stay whole. Undefined where the mode isn't one of the camera's,
 * or the region doesn't lie in it.
 */
export function frameSize(
  camera: Camera,
  mode: number,
  roi: Region | null,
  binning: Binning,
  format: PixelFormat,
): { width: number; height: number } | undefined {
  const found = camera.modes.find((one) => one.id === mode)
  if (found === undefined) return undefined
  if (roi !== null && (roi.x + roi.width > found.width || roi.y + roi.height > found.height)) {
    return undefined
  }
  const width = Math.floor((roi?.width ?? found.width) / Math.max(binning.x, 1))
  const height = Math.floor((roi?.height ?? found.height) / Math.max(binning.y, 1))
  const even = (n: number) => n - (n % 2)
  const bayer = format.kind === 'bayer8' || format.kind === 'bayer16'
  return bayer ? { width: even(width), height: even(height) } : { width, height }
}
