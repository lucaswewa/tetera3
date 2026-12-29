/**
 * The camera as Settings can tell it is set now, and what follows for the camera's records:
 * whether one is stale, and the calibration set the live view corrects with (P3.06, P3.07).
 *
 * The camera Thing serves its model, its serial and its modes in `capabilities`, its mode, and
 * its format, binning and region in `config` (P1.17); an `objective` Thing serves the objective
 * in place, where the instrument has a turret: with none, a record's objective is none. A record
 * is stale unless its setup is the camera's now in every part (ADR-0039, 9), but the mapping,
 * which follows the binning and the region (ADR-0041, 16), as `tetera-calibration` decides.
 */
import type {
  Binning,
  CalibrationSet,
  CalibrationSets,
  DarkPart,
  PixelFormat,
  Rect,
  SetVersion,
  Setup,
} from './records'
import { isBinning, isNumber, isObject, isPixelFormat, isRect } from './records'
import { formatNumber, listed } from './words'

/** The camera's Thing. */
export const CAMERA = 'camera'

/** The objective turret's Thing, where the instrument has one. */
export const OBJECTIVE = 'objective'

/** A mode of the camera, as its capabilities give it, in part. */
export interface CameraMode {
  /** Its ID. */
  readonly id: number
  /** Its name. */
  readonly name: string
  /** Its frames' width, pixels. */
  readonly width: number
  /** Their height. */
  readonly height: number
  /** Its formats' kinds, such as `bayer16`. */
  readonly formats: readonly string[]
}

/** The camera as Settings can tell it is set now. */
export interface CameraNow {
  /** Its model. */
  readonly model: string
  /** Its serial, where it has one. */
  readonly serial: string | null
  /** Its mode, by ID. */
  readonly mode: number
  /** Its modes. */
  readonly modes: readonly CameraMode[]
  /** The objective in place, by name: none where the instrument says none, or has no turret. */
  readonly objective: string | null
  /** Its format, binning and region, from its `config`: undefined where it doesn't serve one. */
  readonly layout?: Layout | undefined
}

/** How the camera lays out its frames, besides its mode. */
export interface Layout {
  /** Its pixel format. */
  readonly format: PixelFormat
  /** Its binning on top of the mode. */
  readonly binning: Binning
  /** The region it reads, in the mode's pixels: none for the whole. */
  readonly roi: Rect | null
}

/** The formats of a grey camera, which a white balance has no colour to balance. */
const GREY = ['mono8', 'mono16']

/** The modes in `capabilities`, as far as they read. */
function modesOf(capabilities: Readonly<Record<string, unknown>>): CameraMode[] {
  const modes = Array.isArray(capabilities.modes) ? capabilities.modes : []
  return modes.filter(isObject).flatMap((mode) => {
    if (!Number.isInteger(mode.id)) return []
    const formats = Array.isArray(mode.formats) ? mode.formats : []
    return [
      {
        id: mode.id as number,
        name: typeof mode.name === 'string' ? mode.name : `mode ${String(mode.id)}`,
        width: isNumber(mode.width) ? mode.width : 0,
        height: isNumber(mode.height) ? mode.height : 0,
        formats: formats
          .filter(isObject)
          .map((f) =>
            isObject(f.format) && typeof f.format.kind === 'string' ? f.format.kind : '',
          )
          .filter((kind) => kind !== ''),
      },
    ]
  })
}

/** The layout `config` gives, the camera Thing's: undefined if it doesn't read as one. */
function layoutOf(config: unknown): Layout | undefined {
  if (!isObject(config) || !isPixelFormat(config.format) || !isBinning(config.binning)) {
    return undefined
  }
  const roi = config.roi === null || config.roi === undefined ? null : config.roi
  return roi === null || isRect(roi)
    ? { format: config.format, binning: config.binning, roi }
    : undefined
}

/**
 * The camera now, from its Thing's `capabilities`, `mode` and `config`, and the objective in
 * place, as the `objective` Thing's `current` gives it, `null` for none: undefined until each
 * is known. A `config` of `null` is a camera Thing that serves none: its layout isn't known.
 */
export function cameraNow(
  capabilities: unknown,
  mode: unknown,
  objective: unknown,
  config: unknown,
): CameraNow | undefined {
  if (!isObject(capabilities) || typeof capabilities.model !== 'string') return undefined
  if (!Number.isInteger(mode) || objective === undefined || config === undefined) return undefined
  const named = isObject(objective) && typeof objective.name === 'string' ? objective.name : null
  return {
    model: capabilities.model,
    serial: typeof capabilities.serial === 'string' ? capabilities.serial : null,
    mode: mode as number,
    modes: modesOf(capabilities),
    objective: named,
    layout: layoutOf(config),
  }
}

/** The mode `id`'s name, as the camera now calls it, or its number. */
export function modeName(now: CameraNow, id: number): string {
  return now.modes.find((m) => m.id === id)?.name ?? `mode ${id}`
}

/** Whether the camera is grey in its mode now: every format it offers there is monochrome. */
export function isMonochrome(now: CameraNow): boolean {
  const formats = now.modes.find((m) => m.id === now.mode)?.formats ?? []
  return formats.length > 0 && formats.every((kind) => GREY.includes(kind))
}

/** A pixel format, as a sentence names it: `bayer16 RGGB of 12 bits`. */
export function formatName(format: PixelFormat): string {
  const pattern = format.pattern === undefined ? '' : ` ${format.pattern}`
  const bits = format.significant_bits === undefined ? '' : ` of ${format.significant_bits} bits`
  return `${format.kind}${pattern}${bits}`
}

function sameFormat(a: PixelFormat, b: PixelFormat): boolean {
  return a.kind === b.kind && a.pattern === b.pattern && a.significant_bits === b.significant_bits
}

function sameRoi(a: Rect | null, b: Rect | null): boolean {
  if (a === null || b === null) return a === b
  return a.x === b.x && a.y === b.y && a.width === b.width && a.height === b.height
}

/** Whether a record follows the camera's binning and region, as the mapping does. */
export type Follows = 'nothing' | 'binning and region'

/**
 * How `setup` differs from the camera now, each part as a sentence says it: none if it doesn't.
 * A record that `follows` the binning and the region, as the mapping does, isn't stale for them.
 */
export function differences(setup: Setup, now: CameraNow, follows: Follows = 'nothing'): string[] {
  const said: string[] = []
  if (setup.camera !== now.model) said.push(`another camera, the ${setup.camera}`)
  else if (setup.serial !== now.serial)
    said.push(`another ${setup.camera}, ${setup.serial ?? 'one with no serial'}`)
  if (setup.mode !== now.mode) said.push(`its mode ${modeName(now, setup.mode)}`)
  const layout = now.layout
  if (layout !== undefined && !sameFormat(setup.format, layout.format)) {
    said.push(`its format ${formatName(setup.format)}`)
  }
  if (layout !== undefined && follows === 'nothing') {
    const { x, y } = setup.binning
    if (x !== layout.binning.x || y !== layout.binning.y) {
      said.push(x === 1 && y === 1 ? 'no binning' : `a binning of ${x} × ${y}`)
    }
    if (!sameRoi(setup.roi, layout.roi)) {
      said.push(
        setup.roi === null
          ? 'the whole mode read'
          : `a region of ${setup.roi.width} × ${setup.roi.height} pixels read`,
      )
    }
  }
  if (setup.objective !== now.objective) {
    said.push(setup.objective === null ? 'no objective' : `the ${setup.objective} objective`)
  }
  return said
}

/** What a stale record was measured with, as a sentence says it. */
export function staleWords(
  setup: Setup,
  now: CameraNow,
  follows: Follows = 'nothing',
): string | undefined {
  const said = differences(setup, now, follows)
  return said.length === 0 ? undefined : `It was measured with ${listed(said)}.`
}

/** The setup's frames, as a sentence names them: `1,600 × 1,200 pixel frames`. */
export function framesOf(setup: Setup): string {
  const n = (v: number) => v.toLocaleString('en-GB')
  return `${n(setup.width)} × ${n(setup.height)} pixel frames`
}

/** A set as Settings has it: the set and its current version, the newest. */
export interface CurrentSet {
  /** The set. */
  readonly set: CalibrationSet
  /** Its current version. */
  readonly version: SetVersion
}

/**
 * The set the live view corrects with on the camera now: the set whose setup is the camera's, as
 * far as Settings can tell, the most lately changed if more than one is; and its newest version.
 */
export function currentSet(sets: CalibrationSets, now: CameraNow): CurrentSet | undefined {
  const fits = sets.sets.flatMap((set) => {
    const version = set.versions.at(-1)
    return version === undefined || differences(set.setup, now).length > 0 ? [] : [{ set, version }]
  })
  const when = (current: CurrentSet) => Date.parse(current.version.created)
  return fits.sort((a, b) => when(b) - when(a))[0]
}

/** How near an exposure a dark must be to be its, a share of it (`tetera-store`'s). */
export const EXPOSURE_TOLERANCE = 0.02

/** Whether two gains are one, but for their decimals' rounding (`tetera-store`'s). */
export function sameGain(a: number, b: number): boolean {
  return Math.abs(a - b) <= 1e-9 * Math.max(Math.abs(a), Math.abs(b), 1)
}

/** The dark of `version` that the live view subtracts at `exposure_ms` and `gain`: the nearest. */
export function darkFor(
  version: SetVersion,
  exposureMs: number,
  gain: number,
): DarkPart | undefined {
  const near = version.darks.filter(
    (d) =>
      sameGain(d.gain, gain) &&
      Math.abs(d.exposure_ms - exposureMs) <= EXPOSURE_TOLERANCE * exposureMs,
  )
  const off = (d: DarkPart) => Math.abs(d.exposure_ms - exposureMs)
  return near.sort((a, b) => off(a) - off(b))[0]
}

/** An exposure and gain, as a sentence says them: `15.57 ms, gain 1`. */
export function exposureWords(exposureMs: number, gain: number | null): string {
  const ms = `${Number(exposureMs.toPrecision(6)).toLocaleString('en-GB')} ms`
  return gain === null ? ms : `${ms}, gain ${Number(gain.toPrecision(4)).toLocaleString('en-GB')}`
}

/** A white balance's gains, as a sentence says them. */
export function gainsWords(gains: readonly number[]): string {
  const [r = 1, g = 1, b = 1] = gains
  return `red × ${formatNumber(r, 3)}, green × ${formatNumber(g, 3)}, blue × ${formatNumber(b, 3)}`
}
