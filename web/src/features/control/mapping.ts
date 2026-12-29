/**
 * The camera–stage mapping (P3.02, ADR-0041) as the Control tab's double-click reads it, after
 * its decision 16: the record the settings store keeps, typed here by hand beside the code that
 * reads it (ADR-0039, 8), since the service types a record's values as anything; whether it holds
 * for the camera as it is set now; and the stage's move that brings a point of the image to its
 * middle. After tetera-calibration's `mapping/arithmetic.rs`, and tested on its tests' numbers.
 * Pure: the tab reads the record and the camera, and moves the stage.
 */
import type { Point } from '../live-image'

/** The mapping's owner in the settings store. */
export const MAPPING_OWNER = 'calibration.camera_stage_mapping'

/** The version of its record that the tab reads. */
export const MAPPING_VERSION = 1

/** A pixel format, as the service writes it: its kind, and what the kind needs, such as bits. */
export interface PixelFormat {
  readonly kind: string
  readonly [detail: string]: unknown
}

/** Binning: how many of the mode's pixels across and down make one. */
export interface Binning {
  readonly x: number
  readonly y: number
}

/** A region of the sensor, in the mode's pixels: its top left corner, and its size. */
export interface Region {
  readonly x: number
  readonly y: number
  readonly width: number
  readonly height: number
}

/** The camera as a calibration was made with it, or as it is set now (ADR-0039, 4). */
export interface Setup {
  /** The camera's model. */
  readonly camera: string
  /** Its serial number, where it has one. */
  readonly serial: string | null
  /** Its mode's ID. */
  readonly mode: number
  /** Its pixel format. */
  readonly format: PixelFormat
  /** Its binning. */
  readonly binning: Binning
  /** Its region, or none for the mode's whole frame. */
  readonly roi: Region | null
  /** Its frames' width, pixels. */
  readonly width: number
  /** Its frames' height, pixels. */
  readonly height: number
  /** The objective in place, where the microscope knows it. */
  readonly objective: string | null
}

/** A 2 × 2 matrix, by rows. */
export type Matrix = readonly [readonly [number, number], readonly [number, number]]

/** The mapping's record, as far as the double-click reads it. */
export interface CameraStageMapping {
  /** The camera it was measured with. */
  readonly setup: Setup
  /** When it was made, by the service's clock. */
  readonly made: string
  /**
   * By rows, the stage's move, µm, that moves the image's content a pixel of the frames measured
   * right, its first column, and a pixel down, its second.
   */
  readonly image_to_stage: Matrix
  /** The stage's step, µm, as the mapping was measured with it. */
  readonly step_um: number
}

/** A move of the stage, µm. */
export interface Move {
  readonly x: number
  readonly y: number
}

/** What the settings store's `read` gives: a record, with the version it was written in. */
export interface Kept {
  readonly version: number
  readonly values: Readonly<Record<string, unknown>>
}

/** What makes a record not hold for the camera now: the first of these that differs. */
export type Stale = 'camera' | 'mode' | 'format' | 'objective'

/**
 * The record kept, read: undefined where there is none, and `unreadable` where it is of another
 * version, or isn't a mapping's record.
 */
export function mappingOf(
  kept: Kept | null | undefined,
): CameraStageMapping | 'unreadable' | undefined {
  if (kept === null || kept === undefined) return undefined
  if (kept.version !== MAPPING_VERSION) return 'unreadable'
  const { made, image_to_stage, step_um } = kept.values
  const setup = setupOf(kept.values.setup)
  if (setup === undefined || typeof made !== 'string' || !isMatrix(image_to_stage)) {
    return 'unreadable'
  }
  if (typeof step_um !== 'number') return 'unreadable'
  return { setup, made, image_to_stage, step_um }
}

/**
 * Why a record made with the camera set up as `then` doesn't hold for it as set up as `now`, or
 * undefined where it does: as tetera-calibration's `is_stale`, the same camera, by its model and
 * serial number, in the same mode and pixel format, through the same objective. Binning and the
 * region may change: the move follows them.
 */
export function staleness(then: Setup, now: Setup): Stale | undefined {
  if (then.camera !== now.camera || then.serial !== now.serial) return 'camera'
  if (then.mode !== now.mode) return 'mode'
  if (canonical(then.format) !== canonical(now.format)) return 'format'
  if (then.objective !== now.objective) return 'objective'
  return undefined
}

/**
 * The record's matrix for the frames now, set up as `now`: a pixel now is so many of the pixels
 * measured, along each axis, as its binning is of theirs. Undefined where the record doesn't
 * hold for `now`, or isn't one to move by: its matrix with no inverse, or its step not a length.
 */
export function matrixFor(record: CameraStageMapping, now: Setup): Matrix | undefined {
  if (staleness(record.setup, now) !== undefined) return undefined
  if (!(Number.isFinite(record.step_um) && record.step_um > 0)) return undefined
  const then = record.setup.binning
  const rx = now.binning.x / then.x
  const ry = now.binning.y / then.y
  const [[a, b], [c, d]] = record.image_to_stage
  const matrix: Matrix = [
    [a * rx, b * ry],
    [c * rx, d * ry],
  ]
  return invertible(matrix) ? matrix : undefined
}

/**
 * The stage's move that brings what the frames now show at `point` to their middle: `point` as
 * the live image gives it, from the image's centre as shares of its width and height, which are
 * the same shares of the camera's frames. The matrix for the frames now times the way from the
 * point to the middle, as tetera-calibration's `Mapping::to_middle`. Undefined where
 * {@link matrixFor} is.
 */
export function toMiddle(record: CameraStageMapping, now: Setup, point: Point): Move | undefined {
  const matrix = matrixFor(record, now)
  if (matrix === undefined) return undefined
  // From the frames' top left, in their pixels: the shares run from -0.5 to 0.5.
  const px = (point.x + 0.5) * now.width
  const py = (point.y + 0.5) * now.height
  const dx = now.width / 2 - px
  const dy = now.height / 2 - py
  const [[a, b], [c, d]] = matrix
  return { x: a * dx + b * dy, y: c * dx + d * dy }
}

/** Below this, a determinant is taken as none, as tetera-core's `Affine2::inverse` takes it. */
const SINGULAR = 1e-12

/** Whether `matrix` has an inverse, every entry of it finite. */
function invertible([[a, b], [c, d]]: Matrix): boolean {
  const det = a * d - b * c
  if (!(Math.abs(det) >= SINGULAR)) return false
  return [d / det, -b / det, -c / det, a / det].every(Number.isFinite)
}

/** `format`, its details in one order: two formats are the same where these are. */
function canonical(format: PixelFormat): string {
  return JSON.stringify(
    Object.keys(format)
      .sort()
      .map((key) => [key, format[key]]),
  )
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

function isCount(value: unknown): value is number {
  return typeof value === 'number' && Number.isInteger(value) && value >= 0
}

function isBinning(value: unknown): value is Binning {
  return isRecord(value) && isCount(value.x) && isCount(value.y) && value.x > 0 && value.y > 0
}

function isRegion(value: unknown): value is Region {
  return (
    isRecord(value) &&
    isCount(value.x) &&
    isCount(value.y) &&
    isCount(value.width) &&
    isCount(value.height)
  )
}

/** `value` as a setup, what may be missing as none; undefined where it isn't one. */
function setupOf(value: unknown): Setup | undefined {
  if (!isRecord(value)) return undefined
  const { camera, mode, format, binning, width, height } = value
  const serial = value.serial ?? null
  const roi = value.roi ?? null
  const objective = value.objective ?? null
  const fits =
    typeof camera === 'string' &&
    (serial === null || typeof serial === 'string') &&
    isCount(mode) &&
    isRecord(format) &&
    typeof format.kind === 'string' &&
    isBinning(binning) &&
    (roi === null || isRegion(roi)) &&
    isCount(width) &&
    isCount(height) &&
    width > 0 &&
    height > 0 &&
    (objective === null || typeof objective === 'string')
  if (!fits) return undefined
  return {
    camera,
    serial,
    mode,
    format: format as PixelFormat,
    binning,
    roi,
    width,
    height,
    objective,
  }
}

function isMatrix(value: unknown): value is Matrix {
  const isRow = (row: unknown) =>
    Array.isArray(row) && row.length === 2 && row.every((v) => typeof v === 'number')
  return Array.isArray(value) && value.length === 2 && value.every(isRow)
}
