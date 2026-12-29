/**
 * The calibrations' records (ADR-0039), as Settings reads them: through the `settings` Thing's
 * `read`, each owner's values, typed here by hand from `tetera-calibration`'s rustdoc, which is
 * their schema, and from `tetera-store`'s for the calibration sets' index (P3.06). A record kept
 * in a version this app doesn't know, or whose values don't read as its type, is taken as
 * missing, and Settings says so.
 */

/** A JSON object's values, by name. */
export type Json = Readonly<Record<string, unknown>>

/** Whether `value` is a JSON object. */
export function isObject(value: unknown): value is Json {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

/** Whether `value` is a finite number. */
export function isNumber(value: unknown): value is number {
  return typeof value === 'number' && Number.isFinite(value)
}

/** Whether `value` is a whole number, 0 or more. */
function isCount(value: unknown): value is number {
  return Number.isInteger(value) && (value as number) >= 0
}

/** Whether `value` is a whole number. */
function isWhole(value: unknown): value is number {
  return Number.isInteger(value)
}

/** Whether `value` is text. */
function isText(value: unknown): value is string {
  return typeof value === 'string'
}

/** Whether `value` is a moment in RFC 3339. */
function isTime(value: unknown): value is string {
  return typeof value === 'string' && !Number.isNaN(Date.parse(value))
}

/** Whether `value` is a list whose items `is` takes. */
function isList(value: unknown, is: (item: unknown) => boolean): value is readonly unknown[] {
  return Array.isArray(value) && value.every(is)
}

/** Whether `value` is a list of `n` finite numbers. */
function isNumbers(value: unknown, n: number): value is readonly number[] {
  return isList(value, isNumber) && value.length === n
}

/** A record's kind: its owner in the settings store, the version this app reads, and its reader. */
export interface RecordKind<T> {
  /** Its owner. */
  readonly owner: string
  /** The version of it this app reads. */
  readonly version: number
  /** Its values, if they read as it. */
  readonly read: (values: unknown) => T | undefined
}

/** A record as Settings has it. */
export type Kept<T> =
  /** Being read. */
  | { readonly state: 'reading' }
  /** None is kept: the calibration hasn't been run. */
  | { readonly state: 'none' }
  /** Kept, and read. */
  | { readonly state: 'kept'; readonly record: T }
  /** Kept in a version this app doesn't read: taken as missing. */
  | { readonly state: 'other-version'; readonly version: number }
  /** Kept, but its values don't read as the record: taken as missing. */
  | { readonly state: 'unreadable' }
  /** The read failed: why. */
  | { readonly state: 'failed'; readonly why: string }
  /** The microscope serves no `settings` Thing to read it through. */
  | { readonly state: 'unserved' }

/** What `settings`' `read` gave for `kind`'s owner, as Settings has it. */
export function interpret<T>(kind: RecordKind<T>, output: unknown): Kept<T> {
  if (output === null || output === undefined) return { state: 'none' }
  if (!isObject(output) || !isCount(output.version)) return { state: 'unreadable' }
  if (output.version !== kind.version) return { state: 'other-version', version: output.version }
  const record = kind.read(output.values)
  return record === undefined ? { state: 'unreadable' } : { state: 'kept', record }
}

// The setup: what a record was measured with.

/** A frame's pixel format, as `tetera-core` serialises it. */
export interface PixelFormat {
  /** `bayer8`, `bayer16`, `mono8`, `mono16`, `rgb8`, `rgb16`, `rgba8` or `planar_f32`. */
  readonly kind: string
  /** A Bayer format's pattern, such as `RGGB`. */
  readonly pattern?: string
  /** A 16-bit format's significant bits. */
  readonly significant_bits?: number
}

/** A binning, across and down. */
export interface Binning {
  /** Across. */
  readonly x: number
  /** Down. */
  readonly y: number
}

/** A region of a frame, in the mode's pixels. */
export interface Rect {
  /** Its first column. */
  readonly x: number
  /** Its first row. */
  readonly y: number
  /** Its width. */
  readonly width: number
  /** Its height. */
  readonly height: number
}

/** What a record was measured with (`tetera_calibration::Setup`): the camera as set, and the objective. */
export interface Setup {
  /** The camera's model, as its capabilities give it. */
  readonly camera: string
  /** Its serial, where it has one. */
  readonly serial: string | null
  /** Its mode, by ID. */
  readonly mode: number
  /** Its pixel format. */
  readonly format: PixelFormat
  /** Its binning. */
  readonly binning: Binning
  /** Its region, in the mode's pixels: none for the whole. */
  readonly roi: Rect | null
  /** The frames' width, pixels. */
  readonly width: number
  /** The frames' height, pixels. */
  readonly height: number
  /** The objective in place, by name: none where the instrument says none. */
  readonly objective: string | null
}

/** Whether `value` is a region. */
export function isRect(value: unknown): value is Rect {
  return (
    isObject(value) &&
    isCount(value.x) &&
    isCount(value.y) &&
    isCount(value.width) &&
    isCount(value.height)
  )
}

/** Whether `value` is a pixel format. */
export function isPixelFormat(value: unknown): value is PixelFormat {
  return (
    isObject(value) &&
    isText(value.kind) &&
    (value.pattern === undefined || isText(value.pattern)) &&
    (value.significant_bits === undefined || isCount(value.significant_bits))
  )
}

/** Whether `value` is a binning. */
export function isBinning(value: unknown): value is Binning {
  return isObject(value) && isCount(value.x) && isCount(value.y)
}

/** Whether `value` is a setup. */
export function isSetup(value: unknown): value is Setup {
  return (
    isObject(value) &&
    isText(value.camera) &&
    (value.serial === null || isText(value.serial)) &&
    isCount(value.mode) &&
    isPixelFormat(value.format) &&
    isBinning(value.binning) &&
    (value.roi === null || isRect(value.roi)) &&
    isCount(value.width) &&
    isCount(value.height) &&
    (value.objective === null || isText(value.objective))
  )
}

// The camera–stage mapping (P3.02, ADR-0041).

/** A vector, x and y. */
export interface Vector {
  /** Along x. */
  readonly x: number
  /** Along y. */
  readonly y: number
}

/** What a mapping's matrix says of the camera against the stage. */
export interface Geometry {
  /** A pixel's side on the stage, µm. */
  readonly pixel_um: number
  /** The image's turn against the stage's axes, degrees, from −180 to 180. */
  readonly rotation_deg: number
  /** Whether the image is mirrored against the stage. */
  readonly mirrored: boolean
  /** How much longer a pixel is across than down, as a share of the two's mean. */
  readonly anisotropy: number
  /** How far the image's axes lie from square on the stage, degrees. */
  readonly skew_deg: number
}

/** What was measured on one axis. */
export interface AxisMeasured {
  /** The axis, x or y. */
  readonly axis: string
  /** The move it sized and made on it, µm. */
  readonly move_um: number
  /** How many of its moves the fit kept. */
  readonly kept: number
  /** How many were left out, their registration unsure. */
  readonly unsure: number
  /** How many were left out, taking up the stage's play. */
  readonly play: number
  /** The stage's backlash on it, µm, where the runs gave one. */
  readonly backlash_um: number | null
}

/** Why a move was left out of the fit: its registration unsure, or the stage's play. */
export type LeftOut = 'unsure' | 'play'

/** A move measured. */
export interface MappingMove {
  /** The axis it moved along. */
  readonly axis: string
  /** Its run on the axis, from 0: the even ones up the axis, the odd ones down. */
  readonly run: number
  /** The stage's displacement, µm. */
  readonly stage: Vector
  /** How far the image's content moved, pixels of the frames measured. */
  readonly shift: Vector
  /** How sure its registration was. */
  readonly ratio: number
  /** Why the fit left it out: none if it was kept. */
  readonly left_out: LeftOut | null
}

/** A 2 × 2 matrix, by rows. */
export type Matrix2 = readonly [readonly [number, number], readonly [number, number]]

/** The camera–stage mapping, `calibration.camera_stage_mapping`. */
export interface CameraStageMapping {
  /** What it was measured with. */
  readonly setup: Setup
  /** When it was made. */
  readonly made: string
  /**
   * The stage's move, µm, that moves the image's content by a pixel of the frames measured:
   * its first column for a pixel right, its second for one down.
   */
  readonly image_to_stage: Matrix2
  /** The stage's step, µm, as it was measured. */
  readonly step_um: number
  /** What the matrix says of the camera against the stage. */
  readonly geometry: Geometry
  /** How far the moves kept strayed from the fit, as a share of the moves' mean length. */
  readonly residual: number
  /** What was measured on each axis. */
  readonly axes: readonly AxisMeasured[]
  /** Every move measured, in order. */
  readonly moves: readonly MappingMove[]
}

function isVector(value: unknown): value is Vector {
  return isObject(value) && isNumber(value.x) && isNumber(value.y)
}

function isMatrix2(value: unknown): value is Matrix2 {
  return isList(value, (row) => isNumbers(row, 2)) && value.length === 2
}

function isGeometry(value: unknown): value is Geometry {
  return (
    isObject(value) &&
    isNumber(value.pixel_um) &&
    isNumber(value.rotation_deg) &&
    typeof value.mirrored === 'boolean' &&
    isNumber(value.anisotropy) &&
    isNumber(value.skew_deg)
  )
}

function isAxisMeasured(value: unknown): value is AxisMeasured {
  return (
    isObject(value) &&
    isText(value.axis) &&
    isNumber(value.move_um) &&
    isCount(value.kept) &&
    isCount(value.unsure) &&
    isCount(value.play) &&
    (value.backlash_um === null || isNumber(value.backlash_um))
  )
}

function isMappingMove(value: unknown): value is MappingMove {
  return (
    isObject(value) &&
    isText(value.axis) &&
    isCount(value.run) &&
    isVector(value.stage) &&
    isVector(value.shift) &&
    isNumber(value.ratio) &&
    (value.left_out === null || value.left_out === 'unsure' || value.left_out === 'play')
  )
}

/** The mapping in `values`, if they read as one. */
export function readMapping(values: unknown): CameraStageMapping | undefined {
  const ok =
    isObject(values) &&
    isSetup(values.setup) &&
    isTime(values.made) &&
    isMatrix2(values.image_to_stage) &&
    isNumber(values.step_um) &&
    isGeometry(values.geometry) &&
    isNumber(values.residual) &&
    isList(values.axes, isAxisMeasured) &&
    isList(values.moves, isMappingMove)
  return ok ? (values as unknown as CameraStageMapping) : undefined
}

/** The camera–stage mapping's record. */
export const MAPPING: RecordKind<CameraStageMapping> = {
  owner: 'calibration.camera_stage_mapping',
  version: 1,
  read: readMapping,
}

// The stage measured (P3.05, ADR-0044).

/** How an end was found: by the image, or at a limit the search was held to. */
export type Found = 'image' | 'travel' | 'bound'

/** An end of an axis's range. */
export interface End {
  /** Where it is, µm, as the stage counted when it was measured. */
  readonly at_um: number
  /** How it was found. */
  readonly found: Found
}

/** The parasitic z: how far the focus moved in z at each end, µm. */
export interface Focus {
  /** At the low end. */
  readonly at_min_um: number
  /** At the high end. */
  readonly at_max_um: number
}

/** The range along one axis. */
export interface AxisRange {
  /** The end found moving down the axis. */
  readonly min: End
  /** The end found moving up it. */
  readonly max: End
  /** From one end to the other, µm. */
  readonly travel_um: number
  /** The same, in the stage's steps. */
  readonly travel_steps: number
  /** Halfway between the ends, µm. */
  readonly middle_um: number
  /** The check step, µm: how near the true end an end the image found lies. */
  readonly check_um: number
  /** How many µm of the stage a pixel of the image was along the axis. */
  readonly um_per_px: number
  /** The parasitic z, where autofocus ran at the ends. */
  readonly focus: Focus | null
}

/** An axis's travel, µm: an end the stage doesn't give is null, as JSON has no infinity. */
export interface Span {
  /** Its low end. */
  readonly min: number | null
  /** Its high end. */
  readonly max: number | null
}

/** How the stage's frame counted along one axis. */
export interface AxisFraming {
  /** The axis's travel in the frame. */
  readonly travel: Span
  /** Whether the frame counted the axis the other way from the stage's own. */
  readonly inverted: boolean
}

/** How the stage's frame counted, along each axis. */
export interface Framing {
  /** Along x. */
  readonly x: AxisFraming
  /** Along y. */
  readonly y: AxisFraming
  /** Along z. */
  readonly z: AxisFraming
}

/** The range of motion. */
export interface Range {
  /** What it was measured with. */
  readonly setup: Setup
  /** When it was made. */
  readonly made: string
  /** How the stage's frame counted then. */
  readonly framing: Framing
  /** Along x. */
  readonly x: AxisRange
  /** Along y. */
  readonly y: AxisRange
  /** When the stage was last moved to its middle: none if it hasn't been. */
  readonly recentred: string | null
}

/** The backlash along one axis. */
export interface AxisBacklash {
  /** The motion lost turning back, µm. */
  readonly um: number
  /** The same, in the stage's steps. */
  readonly steps: number
  /** Each turn's, µm. */
  readonly turns_um: readonly number[]
  /** The move each turn made, µm. */
  readonly move_um: number
}

/** The backlash measured. */
export interface MeasuredBacklash {
  /** What it was measured with. */
  readonly setup: Setup
  /** When it was made. */
  readonly made: string
  /** Along x. */
  readonly x: AxisBacklash
  /** Along y. */
  readonly y: AxisBacklash
}

/** The stage a record was measured on. */
export interface StageId {
  /** Its maker and model. */
  readonly model: string
  /** Its step, µm. */
  readonly step_um: number
  /** Each axis's length of travel, µm. */
  readonly travel_um: { readonly x: number; readonly y: number; readonly z: number }
}

/** The stage measured, `calibration.stage`: each workflow's part, kept as its run left it. */
export interface StageCalibration {
  /** The stage it was measured on. */
  readonly stage: StageId
  /** The range of motion, if measured. */
  readonly range: Range | null
  /** The backlash, if measured. */
  readonly backlash: MeasuredBacklash | null
  /** The z direction, if seen: Settings › Stage's own switch sets z's inversion. */
  readonly z_direction: unknown
}

function isEnd(value: unknown): value is End {
  return (
    isObject(value) &&
    isNumber(value.at_um) &&
    (value.found === 'image' || value.found === 'travel' || value.found === 'bound')
  )
}

function isFocus(value: unknown): value is Focus {
  return isObject(value) && isNumber(value.at_min_um) && isNumber(value.at_max_um)
}

function isAxisRange(value: unknown): value is AxisRange {
  return (
    isObject(value) &&
    isEnd(value.min) &&
    isEnd(value.max) &&
    isNumber(value.travel_um) &&
    isWhole(value.travel_steps) &&
    isNumber(value.middle_um) &&
    isNumber(value.check_um) &&
    isNumber(value.um_per_px) &&
    (value.focus === null || isFocus(value.focus))
  )
}

function isAxisFraming(value: unknown): value is AxisFraming {
  const end = (v: unknown) => v === null || isNumber(v)
  return (
    isObject(value) &&
    isObject(value.travel) &&
    end(value.travel.min) &&
    end(value.travel.max) &&
    typeof value.inverted === 'boolean'
  )
}

function isRange(value: unknown): value is Range {
  return (
    isObject(value) &&
    isSetup(value.setup) &&
    isTime(value.made) &&
    isObject(value.framing) &&
    isAxisFraming(value.framing.x) &&
    isAxisFraming(value.framing.y) &&
    isAxisFraming(value.framing.z) &&
    isAxisRange(value.x) &&
    isAxisRange(value.y) &&
    (value.recentred === null || isTime(value.recentred))
  )
}

function isAxisBacklash(value: unknown): value is AxisBacklash {
  return (
    isObject(value) &&
    isNumber(value.um) &&
    isWhole(value.steps) &&
    isList(value.turns_um, isNumber) &&
    isNumber(value.move_um)
  )
}

function isBacklash(value: unknown): value is MeasuredBacklash {
  return (
    isObject(value) &&
    isSetup(value.setup) &&
    isTime(value.made) &&
    isAxisBacklash(value.x) &&
    isAxisBacklash(value.y)
  )
}

function isStageId(value: unknown): value is StageId {
  return (
    isObject(value) &&
    isText(value.model) &&
    isNumber(value.step_um) &&
    isObject(value.travel_um) &&
    isNumber(value.travel_um.x) &&
    isNumber(value.travel_um.y) &&
    isNumber(value.travel_um.z)
  )
}

/** The stage's record in `values`, if they read as one. */
export function readStage(values: unknown): StageCalibration | undefined {
  const ok =
    isObject(values) &&
    isStageId(values.stage) &&
    (values.range === null || isRange(values.range)) &&
    (values.backlash === null || isBacklash(values.backlash))
  return ok ? (values as unknown as StageCalibration) : undefined
}

/** The stage's record. */
export const STAGE_RECORD: RecordKind<StageCalibration> = {
  owner: 'calibration.stage',
  version: 1,
  read: readStage,
}

// The camera's calibration and the background (P3.04, ADR-0043).

/** The exposure the camera's calibration settled on. */
export interface Exposure {
  /** The exposure, ms. */
  readonly exposure: number
  /** The gain, as a factor: none where the camera has none to set. */
  readonly gain: number | null
  /** Where the bright end sat, a share of full scale. */
  readonly level: number
  /** Where it was to sit. */
  readonly target: number
}

/** How a step of the camera's calibration went: it ran, or it was skipped, and why. */
export type Step =
  | {
      readonly workflow: string
      readonly outcome: 'ran'
      readonly summary: string
      readonly output: unknown
    }
  | { readonly workflow: string; readonly outcome: 'skipped'; readonly reason: string }

/** The camera's calibration, `calibration.camera`. */
export interface CameraCalibration {
  /** What it was measured with. */
  readonly setup: Setup
  /** When it was made. */
  readonly made: string
  /** The exposure it settled on. */
  readonly exposure: Exposure
  /** How each step went, in order. */
  readonly steps: readonly Step[]
}

function isStep(value: unknown): value is Step {
  if (!isObject(value) || !isText(value.workflow)) return false
  if (value.outcome === 'ran') return isText(value.summary)
  return value.outcome === 'skipped' && isText(value.reason)
}

function isExposure(value: unknown): value is Exposure {
  return (
    isObject(value) &&
    isNumber(value.exposure) &&
    (value.gain === null || isNumber(value.gain)) &&
    isNumber(value.level) &&
    isNumber(value.target)
  )
}

/** The camera's calibration in `values`, if they read as one. */
export function readCamera(values: unknown): CameraCalibration | undefined {
  const ok =
    isObject(values) &&
    isSetup(values.setup) &&
    isTime(values.made) &&
    isExposure(values.exposure) &&
    isList(values.steps, isStep)
  return ok ? (values as unknown as CameraCalibration) : undefined
}

/** The camera's calibration's record. */
export const CAMERA_RECORD: RecordKind<CameraCalibration> = {
  owner: 'calibration.camera',
  version: 1,
  read: readCamera,
}

/** What a field must pass to hold a sample. */
export interface Detection {
  /** `texture` or `colour`. */
  readonly detector: string
  /** How far from the background is sample. */
  readonly tolerance: number
  /** The percentage of the field a sample covers more of. */
  readonly coverage: number
}

/** The background, `calibration.background`. */
export interface Background {
  /** What it was measured with. */
  readonly setup: Setup
  /** When it was made. */
  readonly made: string
  /** The binning its frames were measured at. */
  readonly binning: number
  /** Their width, binned pixels. */
  readonly width: number
  /** Their height. */
  readonly height: number
  /** Whether the camera is monochrome. */
  readonly monochrome: boolean
  /** How a field is compared with it. */
  readonly detection: Detection
}

function isDetection(value: unknown): value is Detection {
  return (
    isObject(value) &&
    isText(value.detector) &&
    isNumber(value.tolerance) &&
    isNumber(value.coverage)
  )
}

/** The background in `values`, if they read as one. */
export function readBackground(values: unknown): Background | undefined {
  const ok =
    isObject(values) &&
    isSetup(values.setup) &&
    isTime(values.made) &&
    isCount(values.binning) &&
    isCount(values.width) &&
    isCount(values.height) &&
    typeof values.monochrome === 'boolean' &&
    isDetection(values.detection)
  return ok ? (values as unknown as Background) : undefined
}

/** The background's record. */
export const BACKGROUND_RECORD: RecordKind<Background> = {
  owner: 'calibration.background',
  version: 1,
  read: readBackground,
}

// The calibration sets (P3.06, P3.07): the masters and the colour, for the live view.

/** A master, in its set's version's folder. */
export interface Master {
  /** The version it was made in. */
  readonly version: number
  /** Its number there. */
  readonly number: number
}

/** When a part was measured, in which version, and its report. */
export interface Measured<Report = unknown> {
  /** When. */
  readonly at: string
  /** The set's version it was made in. */
  readonly version: number
  /** What its run found. */
  readonly report: Report
}

/** What a master dark's run found. */
export interface DarkReport {
  /** Frames averaged. */
  readonly frames?: number
  /** Its mean, in the sensor's counts. */
  readonly mean?: number
  /** Its hot pixels. */
  readonly hot?: number
}

/** A master dark in a set. */
export interface DarkPart {
  /** Its exposure, ms. */
  readonly exposure_ms: number
  /** Its gain, as a factor. */
  readonly gain: number
  /** The master. */
  readonly master: Master
  /** When it was measured. */
  readonly measured: Measured<DarkReport>
}

/** A master flat in a set. */
export interface FlatPart {
  /** Its exposure, ms. */
  readonly exposure_ms: number
  /** Its gain, as a factor. */
  readonly gain: number
  /** The master. */
  readonly master: Master
  /** Its dark: none while it waits for one, its correction off. */
  readonly dark: Master | null
  /** When it was measured. */
  readonly measured: Measured
}

/** A white balance in a set. */
export interface WhiteBalancePart {
  /** Red's, green's and blue's gains. */
  readonly gains: readonly number[]
  /** When it was measured. */
  readonly measured: Measured
}

/** How far measured colours lay from the references, in ΔE. */
export interface DeltaE {
  /** Their mean. */
  readonly mean: number
  /** The most. */
  readonly max: number
}

/** What a colour matrix's run found. */
export interface ColourReport {
  /** The fit's error on the chart's patches. */
  readonly matrix_error?: DeltaE
  /** The patches measured. */
  readonly patches?: readonly unknown[]
}

/** A colour matrix in a set. */
export interface ColourMatrixPart {
  /** The matrix, 3 × 3, by rows. */
  readonly matrix: readonly (readonly number[])[]
  /** The white balance it was fitted after. */
  readonly white_balance: readonly number[]
  /** When it was measured. */
  readonly measured: Measured<ColourReport>
}

/** A version of a set: what the live view corrects with while it is the set's newest. */
export interface SetVersion {
  /** Its number, from 1. */
  readonly version: number
  /** When it was made. */
  readonly created: string
  /** Its master darks. */
  readonly darks: readonly DarkPart[]
  /** Its master flat. */
  readonly flat: FlatPart | null
  /** Its white balance. */
  readonly white_balance?: WhiteBalancePart | null
  /** Its colour matrix. */
  readonly colour_matrix?: ColourMatrixPart | null
}

/** A set: a setup's versions, the newest last. */
export interface CalibrationSet {
  /** Its ID. */
  readonly id: number
  /** The setup it is for. */
  readonly setup: Setup
  /** Its versions, oldest first. */
  readonly versions: readonly SetVersion[]
}

/** The calibration sets' index, `calibration.sets`. */
export interface CalibrationSets {
  /** Every set. */
  readonly sets: readonly CalibrationSet[]
}

function isMaster(value: unknown): value is Master {
  return isObject(value) && isCount(value.version) && isCount(value.number)
}

function isMeasured(value: unknown): value is Measured {
  return isObject(value) && isTime(value.at) && isCount(value.version)
}

function isDark(value: unknown): value is DarkPart {
  return (
    isObject(value) &&
    isNumber(value.exposure_ms) &&
    isNumber(value.gain) &&
    isMaster(value.master) &&
    isMeasured(value.measured)
  )
}

function isFlat(value: unknown): value is FlatPart {
  return (
    isObject(value) &&
    isNumber(value.exposure_ms) &&
    isNumber(value.gain) &&
    isMaster(value.master) &&
    (value.dark === null || isMaster(value.dark)) &&
    isMeasured(value.measured)
  )
}

function isWhiteBalance(value: unknown): value is WhiteBalancePart {
  return isObject(value) && isNumbers(value.gains, 3) && isMeasured(value.measured)
}

function isColourMatrix(value: unknown): value is ColourMatrixPart {
  return (
    isObject(value) &&
    isList(value.matrix, (row) => isNumbers(row, 3)) &&
    (value.matrix as readonly unknown[]).length === 3 &&
    isNumbers(value.white_balance, 3) &&
    isMeasured(value.measured)
  )
}

function isVersion(value: unknown): value is SetVersion {
  const optional = (v: unknown, is: (v: unknown) => boolean) =>
    v === undefined || v === null || is(v)
  return (
    isObject(value) &&
    isCount(value.version) &&
    isTime(value.created) &&
    isList(value.darks, isDark) &&
    (value.flat === null || isFlat(value.flat)) &&
    optional(value.white_balance, isWhiteBalance) &&
    optional(value.colour_matrix, isColourMatrix)
  )
}

function isSet(value: unknown): value is CalibrationSet {
  return (
    isObject(value) &&
    isCount(value.id) &&
    isSetup(value.setup) &&
    isList(value.versions, isVersion)
  )
}

/** The sets' index in `values`, if they read as one. */
export function readSets(values: unknown): CalibrationSets | undefined {
  const ok = isObject(values) && isList(values.sets, isSet)
  return ok ? (values as unknown as CalibrationSets) : undefined
}

/** The calibration sets' index. */
export const SETS_RECORD: RecordKind<CalibrationSets> = {
  owner: 'calibration.sets',
  version: 1,
  read: readSets,
}
