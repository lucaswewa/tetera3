/**
 * The calibrations' records (ADR-0039), as the wizard reads them. Each is kept in the settings
 * store under its owner, written by its workflow once a run succeeds, and read through the
 * `settings` Thing's `read`. Each record's schema is its rustdoc, in `tetera-calibration` and
 * `tetera-store`; these types are the parts the wizard shows and judges, written by hand, as
 * ADR-0039 says. A record of a version not known here, or one that doesn't read as its type,
 * counts as missing.
 *
 * Whether a record is stale is judged as far as the app can see the instrument now. The
 * stage's record goes stale with its stage: another model, step or length of travel (ADR-0044,
 * 12). The camera's go stale with its setup (ADR-0039, 9), of which the camera's Thing serves
 * its model, serial and mode; its format, binning and region aren't served, so the app can't
 * judge them (the notes' Left).
 */

/** The records' owners in the settings store, by what the wizard calls them. */
export const OWNERS = {
  stage: 'calibration.stage',
  camera: 'calibration.camera',
  background: 'calibration.background',
  mapping: 'calibration.camera_stage_mapping',
  sets: 'calibration.sets',
} as const

/** One of the records the wizard reads. */
export type RecordName = keyof typeof OWNERS

/** The records the wizard reads, in the order it reads them. */
export const RECORDS = Object.keys(OWNERS) as readonly RecordName[]

/** The version of each record this app reads: one of another is missing. */
export const VERSIONS: Readonly<Record<RecordName, number>> = {
  stage: 1,
  camera: 1,
  background: 1,
  mapping: 1,
  sets: 1,
}

/** A record as the settings store keeps it, and its `read` gives it. */
export interface Kept {
  readonly version: number
  readonly values: Readonly<Record<string, unknown>>
}

/** A length, or a place, along each axis, µm. */
export interface Lengths {
  readonly x: number
  readonly y: number
  readonly z: number
}

/** The stage a record was measured on: its model, its step and each axis's length of travel. */
export interface StageId {
  readonly model: string
  readonly step_um: number
  readonly travel_um: Lengths
}

/** How an end of the range was found: by the image, or at a limit the search was held to. */
export type Found = 'image' | 'travel' | 'bound'

/** An end of an axis's range. */
export interface End {
  readonly at_um: number
  readonly found: Found
}

/** An axis's range: its ends, its travel between them, and its middle. */
export interface AxisRange {
  readonly min: End
  readonly max: End
  readonly travel_um: number
  readonly middle_um: number
}

/** The range of motion measured (P3.05). */
export interface Range {
  readonly made: string
  readonly x: AxisRange
  readonly y: AxisRange
  /** When the stage was last brought to the middle, if it was. */
  readonly recentred: string | null
}

/** Which way the stage went for a move up, as the user saw it (P3.05). */
export type Seen = 'up' | 'down'

/** The z direction, as the user confirmed it (P3.05). */
export interface ZDirection {
  readonly made: string
  readonly seen: Seen
  /** Whether z was inverted as it was confirmed. */
  readonly was_inverted: boolean
  /** Whether it must be: what the stage's `axis_inverted.z` is to be. */
  readonly inverted: boolean
}

/** `calibration.stage`: what was measured of the stage, each part once its workflow ran. */
export interface StageRecord {
  readonly stage: StageId
  readonly range: Range | null
  readonly z_direction: ZDirection | null
}

/** What a camera record was measured with: the camera as it was set, and the objective. */
export interface Setup {
  readonly camera: string
  readonly serial: string | null
  readonly mode: number
  readonly objective: string | null
  /** The rest as the record has it: its format, binning, region and size. */
  readonly [part: string]: unknown
}

/** A step of the camera's calibration, after its exposure, and how it went. */
export type CameraStep =
  | {
      readonly workflow: string
      readonly outcome: 'ran'
      readonly summary: string
    }
  | {
      readonly workflow: string
      readonly outcome: 'skipped'
      /** Why: its workflow isn't served, or a white balance on a monochrome camera. */
      readonly reason: string
    }

/** `calibration.camera` (P3.06): the exposure and gain it settled on, and its steps. */
export interface CameraRecord {
  readonly setup: Setup
  readonly made: string
  readonly exposure: {
    /** ms. */
    readonly exposure: number
    readonly gain: number | null
  }
  readonly steps: readonly CameraStep[]
}

/** `calibration.background` (P3.04): the empty view's look, against which a field is judged. */
export interface BackgroundRecord {
  readonly setup: Setup
  readonly made: string
}

/** Why a move was left out of the mapping's fit. */
export type LeftOut = 'unsure' | 'play'

/** A move the mapping measured. */
export interface MappingMove {
  readonly axis: string
  readonly run: number
  readonly left_out: LeftOut | null
}

/** `calibration.camera_stage_mapping` (P3.02): the image's pixels on the stage. */
export interface MappingRecord {
  readonly setup: Setup
  readonly made: string
  readonly geometry: {
    readonly pixel_um: number
    readonly rotation_deg: number
    readonly mirrored: boolean
    readonly anisotropy: number
    readonly skew_deg: number
  }
  /** The fit's residual, pixels. */
  readonly residual: number
  readonly moves: readonly MappingMove[]
}

/** A version of a calibration set, as `calibration.sets` lists it (P3.06). */
export interface SetVersion {
  readonly version: number
  readonly created: string
  readonly darks: readonly { readonly exposure_ms: number; readonly gain: number }[]
  /** Its flat, and the dark it is less: none until one of its exposure and gain is taken. */
  readonly flat: {
    readonly exposure_ms: number
    readonly gain: number
    readonly dark: unknown
  } | null
}

/** A calibration set: one camera setup's masters, each version a run's. */
export interface CalibrationSet {
  readonly id: number
  readonly setup: Setup
  readonly versions: readonly SetVersion[]
}

/** `calibration.sets` (P3.06): each camera setup's set. */
export interface SetsRecord {
  readonly sets: readonly CalibrationSet[]
}

/** Each record, by its name. */
export interface RecordTypes {
  readonly stage: StageRecord
  readonly camera: CameraRecord
  readonly background: BackgroundRecord
  readonly mapping: MappingRecord
  readonly sets: SetsRecord
}

/** The records as they were read: each, or none where it is missing. */
export type Records = { readonly [N in RecordName]: RecordTypes[N] | undefined }

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

const isNumber = (value: unknown): value is number =>
  typeof value === 'number' && Number.isFinite(value)
const isString = (value: unknown): value is string => typeof value === 'string'
const isBoolean = (value: unknown): value is boolean => typeof value === 'boolean'

function lengths(value: unknown): Lengths | undefined {
  if (!isRecord(value) || ![value.x, value.y, value.z].every(isNumber)) return undefined
  return value as unknown as Lengths
}

function stageId(value: unknown): StageId | undefined {
  if (!isRecord(value) || !isString(value.model) || !isNumber(value.step_um)) return undefined
  const travel = lengths(value.travel_um)
  return travel === undefined
    ? undefined
    : { model: value.model, step_um: value.step_um, travel_um: travel }
}

function end(value: unknown): End | undefined {
  if (!isRecord(value) || !isNumber(value.at_um)) return undefined
  return ['image', 'travel', 'bound'].includes(value.found as string)
    ? { at_um: value.at_um, found: value.found as Found }
    : undefined
}

function axisRange(value: unknown): AxisRange | undefined {
  if (!isRecord(value) || !isNumber(value.travel_um) || !isNumber(value.middle_um)) {
    return undefined
  }
  const min = end(value.min)
  const max = end(value.max)
  if (min === undefined || max === undefined) return undefined
  return { min, max, travel_um: value.travel_um, middle_um: value.middle_um }
}

function range(value: unknown): Range | null | undefined {
  if (value === null) return null
  if (!isRecord(value) || !isString(value.made)) return undefined
  const x = axisRange(value.x)
  const y = axisRange(value.y)
  const recentred = value.recentred ?? null
  if (x === undefined || y === undefined || !(recentred === null || isString(recentred))) {
    return undefined
  }
  return { made: value.made, x, y, recentred }
}

function zDirection(value: unknown): ZDirection | null | undefined {
  if (value === null) return null
  if (!isRecord(value) || !isString(value.made)) return undefined
  if (!['up', 'down'].includes(value.seen as string)) return undefined
  if (!isBoolean(value.was_inverted) || !isBoolean(value.inverted)) return undefined
  return {
    made: value.made,
    seen: value.seen as Seen,
    was_inverted: value.was_inverted,
    inverted: value.inverted,
  }
}

function setup(value: unknown): Setup | undefined {
  if (!isRecord(value) || !isString(value.camera) || !isNumber(value.mode)) return undefined
  const serial = value.serial ?? null
  const objective = value.objective ?? null
  if (!(serial === null || isString(serial)) || !(objective === null || isString(objective))) {
    return undefined
  }
  return { ...value, camera: value.camera, serial, mode: value.mode, objective }
}

function cameraStep(value: unknown): CameraStep | undefined {
  if (!isRecord(value) || !isString(value.workflow)) return undefined
  if (value.outcome === 'ran') {
    return { workflow: value.workflow, outcome: 'ran', summary: String(value.summary ?? '') }
  }
  if (value.outcome === 'skipped') {
    return { workflow: value.workflow, outcome: 'skipped', reason: String(value.reason ?? '') }
  }
  return undefined
}

/** `values` as each record, or none if they don't read as it. */
const PARSE: {
  readonly [N in RecordName]: (values: Record<string, unknown>) => RecordTypes[N] | undefined
} = {
  stage(values) {
    const stage = stageId(values.stage)
    const measured = range(values.range ?? null)
    const z = zDirection(values.z_direction ?? null)
    if (stage === undefined || measured === undefined || z === undefined) return undefined
    return { stage, range: measured, z_direction: z }
  },
  camera(values) {
    const set = setup(values.setup)
    const exposure = values.exposure
    if (set === undefined || !isString(values.made) || !isRecord(exposure)) return undefined
    const gain = exposure.gain ?? null
    if (!isNumber(exposure.exposure) || !(gain === null || isNumber(gain))) return undefined
    if (!Array.isArray(values.steps)) return undefined
    const steps = values.steps.map(cameraStep)
    if (steps.some((step) => step === undefined)) return undefined
    return {
      setup: set,
      made: values.made,
      exposure: { exposure: exposure.exposure, gain },
      steps: steps as CameraStep[],
    }
  },
  background(values) {
    const set = setup(values.setup)
    return set === undefined || !isString(values.made)
      ? undefined
      : { setup: set, made: values.made }
  },
  mapping(values) {
    const set = setup(values.setup)
    const g = values.geometry
    if (set === undefined || !isString(values.made) || !isRecord(g)) return undefined
    const numbers = [g.pixel_um, g.rotation_deg, g.anisotropy, g.skew_deg, values.residual]
    if (!numbers.every(isNumber) || !isBoolean(g.mirrored)) return undefined
    if (!Array.isArray(values.moves)) return undefined
    const moves: MappingMove[] = []
    for (const one of values.moves as unknown[]) {
      if (!isRecord(one) || !isString(one.axis) || !isNumber(one.run)) return undefined
      const out = one.left_out ?? null
      if (!(out === null || out === 'unsure' || out === 'play')) return undefined
      moves.push({ axis: one.axis, run: one.run, left_out: out })
    }
    return {
      setup: set,
      made: values.made,
      geometry: {
        pixel_um: g.pixel_um as number,
        rotation_deg: g.rotation_deg as number,
        mirrored: g.mirrored,
        anisotropy: g.anisotropy as number,
        skew_deg: g.skew_deg as number,
      },
      residual: values.residual as number,
      moves,
    }
  },
  sets(values) {
    if (!Array.isArray(values.sets)) return undefined
    const sets: CalibrationSet[] = []
    for (const one of values.sets as unknown[]) {
      if (!isRecord(one) || !isNumber(one.id) || !Array.isArray(one.versions)) return undefined
      const set = setup(one.setup)
      if (set === undefined) return undefined
      const versions: SetVersion[] = []
      for (const v of one.versions as unknown[]) {
        if (!isRecord(v) || !isNumber(v.version) || !isString(v.created)) return undefined
        const darks = Array.isArray(v.darks) ? (v.darks as unknown[]) : []
        if (!darks.every((d) => isRecord(d) && isNumber(d.exposure_ms) && isNumber(d.gain))) {
          return undefined
        }
        const flat = v.flat ?? null
        if (!(flat === null || (isRecord(flat) && isNumber(flat.exposure_ms)))) return undefined
        versions.push({
          version: v.version,
          created: v.created,
          darks: darks as SetVersion['darks'],
          flat: flat as SetVersion['flat'],
        })
      }
      sets.push({ id: one.id, setup: set, versions })
    }
    return { sets }
  },
}

/**
 * Record `name` as the store kept it: none if nothing is kept, if it is of a version this app
 * doesn't read, or if it doesn't read as its type.
 */
export function parseRecord<N extends RecordName>(
  name: N,
  kept: Kept | null | undefined,
): RecordTypes[N] | undefined {
  if (kept === null || kept === undefined || kept.version !== VERSIONS[name]) return undefined
  if (!isRecord(kept.values)) return undefined
  return PARSE[name](kept.values as Record<string, unknown>)
}

/** The stage as the app sees it now: the parts of its capabilities a record is judged by. */
export function stageIdOf(capabilities: unknown): StageId | undefined {
  if (!isRecord(capabilities) || !isString(capabilities.model)) return undefined
  if (!isNumber(capabilities.resolution) || !Array.isArray(capabilities.axes)) return undefined
  const length = (axis: string) => {
    const found: unknown = (capabilities.axes as unknown[]).find(
      (one) => isRecord(one) && one.axis === axis,
    )
    if (!isRecord(found) || !isRecord(found.travel)) return 0
    const { min, max } = found.travel
    return isNumber(min) && isNumber(max) ? max - min : 0
  }
  return {
    model: capabilities.model,
    step_um: capabilities.resolution,
    travel_um: { x: length('x'), y: length('y'), z: length('z') },
  }
}

/**
 * Whether `now` is the stage `kept` was measured on: of its model, its step the same, and each
 * axis travelling as far, to within half a step, as `StageId::is_same` judges it.
 */
export function sameStage(kept: StageId, now: StageId): boolean {
  const step = Math.max(Math.abs(kept.step_um), Math.abs(now.step_um))
  const near = Math.max(step / 2, 1e-9)
  const axes = ['x', 'y', 'z'] as const
  return (
    kept.model === now.model &&
    Math.abs(kept.step_um - now.step_um) <= 1e-9 * step &&
    axes.every((axis) => Math.abs(kept.travel_um[axis] - now.travel_um[axis]) <= near)
  )
}

/** How the camera reads out now, as its `config` says (P1.17): the parts a setup keeps. */
export interface Applied {
  readonly format: unknown
  readonly binning: unknown
  /** The region read out: the whole mode where null. */
  readonly roi: unknown
}

/** The camera as the app sees it now: the parts of its setup its Thing serves. */
export interface CameraNow {
  readonly camera: string
  readonly serial: string | null
  readonly mode: number
  /** Its format, binning and region, where the service serves the configuration it applied. */
  readonly applied?: Applied
}

/**
 * The camera now, from its capabilities, and the configuration it applied where the service
 * serves it, which gives its mode with the rest; else from its `mode`. None until its
 * capabilities are read, with one or the other.
 */
export function cameraNowOf(
  capabilities: unknown,
  mode: unknown,
  config?: unknown,
): CameraNow | undefined {
  if (!isRecord(capabilities) || !isString(capabilities.model)) return undefined
  const serial = capabilities.serial ?? null
  const camera = { camera: capabilities.model, serial: isString(serial) ? serial : null }
  if (
    isRecord(config) &&
    isNumber(config.mode) &&
    config.format !== undefined &&
    config.binning !== undefined
  ) {
    // The mode as it applied it, with its format: `mode`, read with the records, may be older.
    const applied = { format: config.format, binning: config.binning, roi: config.roi ?? null }
    return { ...camera, mode: config.mode, applied }
  }
  return isNumber(mode) ? { ...camera, mode } : undefined
}

/** `value` as JSON whose objects' keys are in order: one text for one value. */
function canonical(value: unknown): string {
  if (Array.isArray(value)) return `[${value.map(canonical).join(',')}]`
  if (isRecord(value)) {
    const keys = Object.keys(value).sort()
    return `{${keys.map((k) => `${JSON.stringify(k)}:${canonical(value[k])}`).join(',')}}`
  }
  return JSON.stringify(value) ?? 'null'
}

/** Whether two values are one, whatever the order of their objects' keys. */
const same = (a: unknown, b: unknown) => canonical(a) === canonical(b)

/**
 * Whether `setup` is of the camera now in its model, serial, mode and format, as far as the
 * app can see them: what a mapping holds for, whatever the binning and region, as
 * `CameraStageMapping::is_stale` judges it. The format is judged where the service serves it.
 */
export function sameFormat(setup: Setup, now: CameraNow): boolean {
  return (
    setup.camera === now.camera &&
    setup.serial === now.serial &&
    setup.mode === now.mode &&
    (now.applied === undefined || same(setup.format, now.applied.format))
  )
}

/**
 * Whether `setup` is of the camera as it is now, in every part the app can see: its model,
 * serial, mode and format, and its binning and region, as `Setup::is_stale` judges the camera's
 * calibration and the empty view. The frame's size follows from them; no Thing serves the
 * objective, so it isn't judged here.
 */
export function sameCamera(setup: Setup, now: CameraNow): boolean {
  return (
    sameFormat(setup, now) &&
    (now.applied === undefined ||
      (same(setup.binning, now.applied.binning) && same(setup.roi ?? null, now.applied.roi)))
  )
}

/** Whether two setups are one, in every part: as a set is found for a setup. */
export function sameSetup(a: Setup, b: Setup): boolean {
  return same(a, b)
}

/** The set kept for `setup`, if there is one. */
export function setFor(sets: SetsRecord | undefined, setup: Setup): CalibrationSet | undefined {
  return sets?.sets.find((set) => sameSetup(set.setup, setup))
}

/** A set's current version: its last. */
export function currentVersion(set: CalibrationSet | undefined): SetVersion | undefined {
  return set?.versions.at(-1)
}
