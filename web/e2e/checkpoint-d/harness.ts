// Checkpoint D's harness (P4.10): what its runs share, by pointer and by keyboard, beside
// Checkpoint C's (P3.11), whose helpers it takes as they are, and the helpers of the phases whose
// features it goes through: P4.07's Slide Scan tab, P4.08's Sequence tab and P4.09's viewer. Each
// run starts the server as e2e/api/service.ts does, with the devices configs/checkpoint-d.toml
// names and the records configs/checkpoint-d/ keeps for them, written to its settings store as
// the script copies them there, the service stopped meanwhile and started again (P3.12's
// `seedSettings`): the conditions, and the calibrations as a run of them on this instrument wrote
// them. The camera's calibration set is taken in the test, by `flat` and `dark` through the
// server, as P3.06's tests take theirs: its frames are kept in the data root, which no record
// names. What the scans made is judged against the simulator's truths, the `simulation` Thing's
// (P3.08): where each tile truly lies, the light the camera's optics truly take away, where the
// focus truly is. Each wait is for what the page shows, or for what the service says, never for a
// time: a bound is where a test fails rather than hangs.
import { readdirSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import type { Page } from '@playwright/test'
import { API_PREFIX, expect, test, type Service } from '../api/service.js'
import { CONFIGS, begun, devicesOf } from '../checkpoint-b/harness.js'
import {
  A_RUN,
  FIRST_LOAD,
  invoke,
  read,
  write,
  type Invocation,
  type Matrix,
  type Theme,
} from '../checkpoint-c/harness.js'
import { seedSettings, type SeededSetting } from '../features/calibrations/kit.js'

/** The checkpoint's configuration, in configs/, and its devices, by role. */
export const CONFIG = 'checkpoint-d.toml'
export const DEVICES = devicesOf(CONFIG)

/**
 * The records the checkpoint's server starts with, from configs/checkpoint-d/, each file's name
 * its owner's: the devices' conditions, the stage's settings, and the calibrations, as Checkpoint
 * C left them (P4.10's notes say how each was taken).
 */
export const RECORDS: readonly SeededSetting[] = readdirSync(join(CONFIGS, 'checkpoint-d'))
  .filter((file) => file.endsWith('.json'))
  .sort()
  .map((file) => {
    const kept = JSON.parse(readFileSync(join(CONFIGS, 'checkpoint-d', file), 'utf8')) as Omit<
      SeededSetting,
      'owner'
    >
    return { owner: file.replace(/\.json$/, ''), version: kept.version, values: kept.values }
  })

/** The records' owners, as the checkpoint expects them: each calibration the wizard asks for. */
const OWNERS = [
  'calibration.background',
  'calibration.camera',
  'calibration.camera_stage_mapping',
  'calibration.stage',
  'device.sim-camera',
  'device.sim-stage',
  'stage',
]

/** What the checkpoint took as it calibrated the camera's set, for judging its pictures. */
export interface Calibrated {
  /** The exposure the camera was calibrated at, ms, as the camera's record has it. */
  readonly exposure: number
  /** The darks' mean, the sensor's offset, in counts. */
  readonly black: number
  /** The sensor's full scale, in counts: its significant bits' most. */
  readonly full: number
  /** The empty slide's capture, taken while the slide was off for the flat. */
  readonly empty: string
}

/**
 * The service calibrated as the checkpoint starts: `RECORDS` kept, the service stopped meanwhile
 * and started again; the camera at the exposure it was calibrated at, which the server doesn't
 * set again as it starts (P4.10's notes, Left); then its set taken through the server as P3.06's
 * tests take it, the flat on the empty slide, lit, and the darks with the light off, the flat
 * waiting for its dark; and its white balance, on the empty slide, as Checkpoint C's set had one,
 * so that the stitched image's glass is white, not the simulator's warm cast: it holds green at
 * 1, so the judges, which read green, judge alike without it. A capture of the empty slide
 * between; and the slide back, tissue.
 */
export async function calibrated(service: Service): Promise<Calibrated> {
  expect(RECORDS.map((one) => one.owner)).toEqual(OWNERS)
  await seedSettings(service, RECORDS)
  const camera = RECORDS.find((one) => one.owner === 'calibration.camera')
  const exposure = (camera?.values.exposure as { exposure: number } | undefined)?.exposure
  expect(exposure, 'the camera record’s exposure').toBeGreaterThan(0)
  await write(service, 'camera', 'exposure', exposure)
  const config = (await read(service, 'camera', 'config')) as {
    format: { significant_bits: number }
  }
  await ran(service, 'simulation', 'remove_sample')
  await ran(service, 'flat', 'run', { settings: {} })
  await ran(service, 'white_balance', 'run', { settings: {} })
  const empty = await ran(service, 'capture', 'run', { settings: { name: EMPTY } })
  await ran(service, 'illumination', 'set_led', { led_on: false })
  const dark = await ran(service, 'dark', 'run', { settings: {} })
  await ran(service, 'illumination', 'set_led', { led_on: true })
  await ran(service, 'simulation', 'load_sample')
  await write(service, 'simulation', 'sample_type', 'tissue')
  const darks = (outputOf(dark) as { darks: { mean: number }[] }).darks
  expect(darks.length, 'the darks taken').toBe(1)
  return {
    exposure: exposure ?? 0,
    black: darks[0]?.mean ?? Number.NaN,
    full: 2 ** config.format.significant_bits - 1,
    empty: (outputOf(empty) as { dataset: string }).dataset,
  }
}

/** The empty slide's capture's name. */
export const EMPTY = 'Checkpoint D empty slide'

/**
 * The app opened in `theme` at Control, once its live image is live: the first wait after the
 * page opens, as the dev server may be transforming the app's modules for the first time.
 */
export async function opened(page: Page, theme: Theme): Promise<void> {
  await page.addInitScript(
    (look) => localStorage.setItem('tetera.look', look),
    JSON.stringify({ theme, accent: 'magenta' }),
  )
  await page.goto('/#/control')
  await expect(page.getByRole('heading', { level: 1, name: 'Control' })).toBeAttached(FIRST_LOAD)
  await expect(page.locator('.control-tab .live-image')).toHaveAttribute(
    'data-status',
    'live',
    FIRST_LOAD,
  )
}

/**
 * `action` of `thing` run straight, as a script would, to its end within a run's bound, not a
 * job's: its record, completed, and its job, where it has one, succeeded. A run that ends any
 * other way fails the test as it ends, with its record and its log, rather than at the bound.
 */
export async function ran(
  service: Service,
  thing: string,
  action: string,
  input: unknown = null,
): Promise<Invocation> {
  let now = await begun(service, thing, action, input)
  const going = () => now.status === 'pending' || now.status === 'running'
  await expect
    .poll(async () => {
      if (going()) {
        const answer = await fetch(`${service.url}${API_PREFIX}/action_invocations/${now.id}`)
        now = (await answer.json()) as Invocation
      }
      return going()
    }, A_RUN)
    .toBe(false)
  expect(now.status, `${thing}/${action}: ${JSON.stringify(now)}`).toBe('completed')
  const job = now.output as { state?: string } | null | undefined
  if (job !== null && typeof job === 'object' && 'state' in job) {
    expect(job.state, `${thing}/${action}: ${JSON.stringify(now)}`).toBe('succeeded')
  }
  return now
}

/** A workflow's run's own output, in its job's result. */
export const outputOf = (record: Invocation): unknown =>
  (record.output as { result?: { output?: unknown } } | undefined)?.result?.output

/**
 * What a step measured, kept with the test's result and said in its output, where the list
 * reporter shows it, so that a run's figures can be recorded: never asserted on beyond its step.
 */
export function noted(type: string, description: string): void {
  test.info().annotations.push({ type, description })
  console.log(`Checkpoint D, ${type}: ${description}`)
}

// Where and how far: the scans' plans.

/**
 * Where step 1's histo scan starts, µm, as the stage counts from where it started: on tissue,
 * with glass within its range, 200 µm from the middle of the stage's travel and far from its
 * ends, where the first field is (ADR-0045). The stage counts from where it was at the server's
 * start, as the server keeps no zero, and the simulator starts there each time.
 */
export const START = { x: -498, y: 300 } as const

/**
 * Step 1's range, µm, in place of the workflow's 5 mm, which would scan the section until its
 * glass surrounded the spiral, hundreds of fields: 300 µm takes six fields, five of tissue and
 * one of glass, passed by, in about 40 s of the laptop's CPU alone (P4.10's notes).
 */
export const RANGE_UM = 300

/** Each dataset's name, as the checkpoint sets it, so that its card is found in the Gallery. */
export const NAMES = {
  histo: 'Checkpoint D histo scan',
  snake: 'Checkpoint D snake',
  timelapse: 'Checkpoint D timelapse',
} as const

/** A stitched image's name: its scan's, and `stitched`, as the `stitch` workflow names it. */
export const stitchedName = (scan: string) => `${scan}, stitched`

// The simulator's truths (P3.08), as far as the checkpoint reads them beyond Checkpoint C.

/** A speck of dust on the camera's optics: fixed on the sensor, where it dims the light. */
export interface Speck {
  /** Its middle, in the sensor's sites. */
  readonly centre: readonly [number, number]
  /** Its spread, sites: a Gaussian's. */
  readonly radius: number
  /** How much of the light it takes at its middle, a share. */
  readonly depth: number
}

/** What the checkpoint reads of the truths. */
export interface Truths {
  readonly camera: {
    readonly pixel: number
    readonly vignetting: number
    readonly light_unevenness: number
    readonly optics_dust: readonly Speck[]
    readonly focus_drift_um_min: number
  }
  readonly image_to_stage: Matrix
}

/** The simulator's truths now. */
export async function truths(service: Service): Promise<Truths> {
  return (await read(service, 'simulation', 'truths')) as Truths
}

/**
 * The z that puts the specimen in focus now, µm, as the simulated camera's truth says: with any
 * stage, grblHAL's simulated one among them.
 */
export async function focusZ(service: Service): Promise<number> {
  const camera = (await read(service, 'simulation', 'camera_truth')) as { in_focus_z: number }
  return camera.in_focus_z
}

/**
 * The z that puts the specimen in focus now, µm, and when, by the server's clock, ns: the clock
 * read from the simulated stage's truth, which only the server's own stage has.
 */
export async function focusNow(service: Service): Promise<{ z: number; mono: number }> {
  const z = await focusZ(service)
  const stage = (await read(service, 'simulation', 'stage_truth')) as { at: { mono: number } }
  return { z, mono: stage.at.mono }
}

/** A frame of a dataset, as the gallery's `frames` gives it, as far as the checkpoint reads it. */
interface Framed {
  readonly frame: {
    /** Its number in the dataset. */
    readonly index: number
    readonly meta: { readonly exposure_start: { readonly mono: number } }
    readonly record: {
      readonly stage: { readonly z: number }
      readonly place: { readonly point: { readonly index: number } }
    }
  }
}

/** The z each frame of `dataset` was taken at, µm, as its record says, in the frames' order. */
export async function zsOf(service: Service, dataset: string): Promise<number[]> {
  const frames = (await invoke(service, 'gallery', 'frames', { dataset })).output as Framed[]
  return frames.map(({ frame }) => frame.record.stage.z)
}

/** Where a frame was taken, and where the focus was as it was taken, µm. */
export interface Focused {
  /** Its number in the dataset. */
  readonly frame: number
  /** The sequence's point it was taken at. */
  readonly point: number
  readonly z: number
  readonly focus: number
}

/**
 * Each frame of `dataset`, the z it was taken at, and the z the truth put the focus at as its
 * exposure began: the focus now, less the drift since, by the server's clock, as P4.06's kit
 * test judges its frames.
 */
export async function focusOf(service: Service, dataset: string): Promise<Focused[]> {
  const now = await focusNow(service)
  const drift = (await truths(service)).camera.focus_drift_um_min
  const frames = (await invoke(service, 'gallery', 'frames', { dataset })).output as Framed[]
  return frames.map(({ frame }) => {
    const minutes = (now.mono - frame.meta.exposure_start.mono) / 60e9
    return {
      frame: frame.index,
      point: frame.record.place.point.index,
      z: frame.record.stage.z,
      focus: now.z - drift * minutes,
    }
  })
}

// A timelapse's run, as the service wrote it: its result, its record and its log (ADR-0050).

/** A point a sequence took, as its record says it. */
export interface PointTaken {
  /** Its number, from 0. */
  readonly point: number
  /** When it was due, from the sequence's start, ms. */
  readonly due_ms: number
  /** When its frame's exposure began, from the start, ms. */
  readonly exposed_ms: number
  /** Its frame's number in the dataset, once written. */
  readonly frame: number | null
  /** Where autofocus put the stage before its frame, z µm, if it focused. */
  readonly focus_um: number | null
  /** Why autofocus failed before its frame, if it did. */
  readonly autofocus_error: string | null
}

/** A sequence's record, `sequence.json`, attached to its dataset as it ends. */
export interface SequenceRecord {
  readonly settings: { readonly interval_s: number; readonly duration_s: number }
  readonly points: number
  /** When it started, in UTC, as RFC 3339: the start its times count from. */
  readonly started: string
  readonly taken: readonly PointTaken[]
  readonly skipped: readonly number[]
  /** `complete` when it ended by itself. */
  readonly ended: string
  readonly reason: string | null
}

/** What a run of `sequence` gives back, as far as the checkpoint reads it. */
export interface SequenceOutput {
  readonly dataset: string
  readonly frames: number
  readonly points: number
  readonly skipped: readonly number[]
  readonly autofocus_failed: readonly number[]
}

/** A line of a run's log, as its invocation keeps it. */
export interface LogLine {
  readonly message: string
  readonly levelname: string
  /** When it was said, in UTC, as RFC 3339. */
  readonly created: string
}

/** `dataset`'s sequence record, as the Gallery serves it among the dataset's artifacts. */
export async function sequenceRecord(service: Service, dataset: string): Promise<SequenceRecord> {
  const answer = await fetch(
    `${service.url}${API_PREFIX}/captures/${dataset}/artifacts/sequence.json`,
  )
  expect(answer.status, `${dataset}'s sequence.json`).toBe(200)
  return (await answer.json()) as SequenceRecord
}

/** The latest run of `thing`'s `action`, whole, with its log: one the page began, say. */
export async function lastRun(
  service: Service,
  thing: string,
  action: string,
): Promise<Invocation & { readonly log: readonly LogLine[] }> {
  const listed = await fetch(`${service.url}${API_PREFIX}/action_invocations`)
  expect(listed.status, 'the service’s invocations').toBe(200)
  const runs = (
    (await listed.json()) as { id: string; action: string; timeRequested: string | null }[]
  )
    .filter((one) => one.action === `${API_PREFIX}/${thing}/${action}`)
    .sort((a, b) => (a.timeRequested ?? '').localeCompare(b.timeRequested ?? ''))
  const last = runs.at(-1)
  expect(last, `a run of ${thing}/${action}`).toBeDefined()
  const answer = await fetch(`${service.url}${API_PREFIX}/action_invocations/${last!.id}`)
  return (await answer.json()) as Invocation & { log: LogLine[] }
}

/** Points as the sequence names them (its `named`): `point 2`, `points 2 and 3`, `points 2 to 4`. */
export function namedPoints(points: readonly number[]): string {
  const [first, second] = points
  if (first === undefined) return 'no point'
  if (second === undefined) return `point ${first}`
  const last = points.at(-1)!
  if (points.length === 2) return `points ${first} and ${second}`
  if (last - first === points.length - 1) return `points ${first} to ${last}`
  return `points ${points.slice(0, -1).join(', ')} and ${last}`
}

/** A skip as the sequence said it: the points it names, and when, ms from the sequence's start. */
export interface SkipSaid {
  readonly points: readonly number[]
  readonly at_ms: number
  readonly level: string
}

/** The warning the sequence says as it finds points to skip (ADR-0050, rule 4). */
const SKIPPED =
  /^Skipped (?:point (\d+)|points (\d+) and (\d+)|points (\d+) to (\d+)): (?:its interval|their intervals) passed while the work before (?:it|them) ran/

/** Each skip `log` says, timed from `started`, the sequence's start in UTC. */
export function skipsSaid(log: readonly LogLine[], started: string): SkipSaid[] {
  const start = Date.parse(started)
  return log.flatMap((line) => {
    const said = SKIPPED.exec(line.message)
    if (said === null) return []
    const [, one, pairFirst, pairSecond, from, to] = said.map(Number)
    const points =
      said[1] !== undefined
        ? [one!]
        : said[2] !== undefined
          ? [pairFirst!, pairSecond!]
          : Array.from({ length: to! - from! + 1 }, (_, k) => from! + k)
    return [{ points, at_ms: Date.parse(line.created) - start, level: line.levelname }]
  })
}

/**
 * How far a skip's time may read early, ms: the log and the record give their times to the
 * microsecond, read here to the millisecond, each.
 */
const READ_TO_MS = 2

/**
 * A timelapse's run judged by what the service wrote of it, its result `output`, its `record` and
 * its `log`, by ADR-0050's rules: every point taken or skipped, once; none taken before its time;
 * the run ended by itself; no autofocus failed; and each skip said in the log as it was found,
 * which is as the work before it ended, once its interval had passed, the point run next being the
 * latest then due, or none once the last point's interval had passed too. A sequence that skips
 * without cause fails here: too early, unsaid, or with a point neither taken nor skipped. Gives
 * back the skips as said.
 */
export function judgedSequence(
  output: SequenceOutput,
  record: SequenceRecord,
  log: readonly LogLine[],
): SkipSaid[] {
  const interval = record.settings.interval_s * 1_000
  const points = Math.floor(record.settings.duration_s / record.settings.interval_s) + 1
  expect(record.points, 'its points, as its record has them').toBe(points)
  expect(output.points, 'its points, as its result has them').toBe(points)
  expect(record.ended, `how it ended: ${record.reason}`).toBe('complete')
  expect(record.reason, 'why it ended early').toBeNull()
  const taken = record.taken.map((one) => one.point)
  expect(
    [...taken, ...record.skipped].sort((a, b) => a - b),
    'every point taken or skipped, once',
  ).toEqual(Array.from({ length: points }, (_, k) => k))
  expect(output.skipped, 'its result’s skips, its record’s').toEqual(record.skipped)
  expect(output.frames, 'its result’s frames, its record’s points taken').toBe(taken.length)
  expect(output.autofocus_failed, 'the points whose autofocus failed').toEqual([])
  for (const one of record.taken) {
    expect(one.autofocus_error, `point ${one.point}'s autofocus`).toBeNull()
    expect(one.focus_um, `point ${one.point}'s focus`).toEqual(expect.any(Number))
    expect(one.due_ms, `point ${one.point}'s time`).toBeCloseTo(one.point * interval, 3)
    expect(one.exposed_ms, `point ${one.point} exposed before its time`).toBeGreaterThanOrEqual(
      one.due_ms,
    )
  }
  const said = skipsSaid(log, record.started)
  expect(
    said.flatMap((skip) => skip.points),
    'the skips its log says, its record’s',
  ).toEqual(record.skipped)
  for (const skip of said) {
    const first = skip.points[0]!
    const last = skip.points.at(-1)!
    const what = `${namedPoints(skip.points)}, skipped at ${skip.at_ms} ms`
    expect(skip.level, `${what}: said as a warning`).toMatch(/^WARN/)
    // Its interval had passed, and every one's before it: the last one named ends latest.
    expect(skip.at_ms, `${what}: before its interval had passed`).toBeGreaterThanOrEqual(
      (last + 1) * interval - READ_TO_MS,
    )
    // Found as the work before it ended: after that work's frame.
    const before = record.taken.findLast((one) => one.point < first)
    expect(before?.point ?? -1, `${what}: the point before it`).toBe(first - 1)
    if (before !== undefined) {
      expect(skip.at_ms, `${what}: before point ${before.point}'s frame`).toBeGreaterThan(
        before.exposed_ms - READ_TO_MS,
      )
    }
    // The point run next, the latest then due; or none, once the last point's had passed too.
    const next = record.taken.find((one) => one.point > last)
    const due = [skip.at_ms - READ_TO_MS, skip.at_ms + READ_TO_MS].map((at) =>
      Math.floor(at / interval),
    )
    if (next === undefined) {
      expect(last, `${what}: the sequence's last point`).toBe(points - 1)
      expect(due[1], `${what}: before the last point's interval had passed`).toBeGreaterThanOrEqual(
        points,
      )
    } else {
      expect(next.point, `${what}: the point run after it`).toBe(last + 1)
      expect(due, `${what}: point ${next.point} not the latest due`).toContain(next.point)
    }
  }
  return said
}

/** `ms` since a sequence began, as the viewer says a frame's time (P4.09's `sinceStart`). */
export function sinceStart(ms: number): string {
  const tenths = Math.max(0, Math.round(ms / 100))
  const h = Math.floor(tenths / 36_000)
  const m = Math.floor(tenths / 600) % 60
  const s = Math.floor(tenths / 10) % 60
  return `${h}:${String(m).padStart(2, '0')}:${String(s).padStart(2, '0')}.${tenths % 10}`
}

// A stitched image's tiles, against the truths.

/** One row of a stitched image's table of its tiles, tiles.csv (P4.04, ADR-0052). */
export interface Tile {
  readonly tile: number
  readonly frame: number
  readonly site: number
  /** Where the stage said it was as the tile's frame was taken, µm. */
  readonly stage_x_um: number
  readonly stage_y_um: number
  /** Where the stitch put the tile's top left in the stitched image, pixels. */
  readonly x_px: number
  readonly y_px: number
}

/** The stitched image `stitched`'s tiles, from its table. */
export async function tilesOf(service: Service, stitched: string): Promise<Tile[]> {
  const answer = await fetch(`${service.url}${API_PREFIX}/captures/${stitched}/artifacts/tiles.csv`)
  expect(answer.ok, `${stitched}'s tiles.csv: ${answer.status}`).toBe(true)
  const [head = '', ...rows] = (await answer.text()).trim().split(/\r?\n/)
  const columns = head.split(',')
  for (const wanted of ['tile', 'frame', 'site', 'stage_x_um', 'stage_y_um', 'x_px', 'y_px']) {
    expect(columns, `tiles.csv's header: ${head}`).toContain(wanted)
  }
  return rows.map(
    (row) =>
      Object.fromEntries(row.split(',').map((value, i) => [columns[i], Number(value)])) as Tile,
  )
}

/**
 * How far each tile lies from where the simulator's truth puts it, pixels. The truth: the stage's
 * moves between the tiles' sites, back through the true mapping, the image moving the other way,
 * as P4.04's kit test takes it, both sets of places about their means. The stage's moves are as
 * it said them, the carriage's truth not being kept with the frames: the scan comes to each site
 * from below on each axis by more than the play (its take-up, ADR-0051), so the carriage lags the
 * count by the same at every site, and the moves between sites are the carriage's.
 */
export function offTruth(tiles: readonly Tile[], matrix: Matrix): number[] {
  const [[a, b], [c, d]] = matrix
  const det = a * d - b * c
  const first = tiles[0]
  if (first === undefined) return []
  const truth = tiles.map((one) => {
    const [sx, sy] = [one.stage_x_um - first.stage_x_um, one.stage_y_um - first.stage_y_um]
    return { x: -(d * sx - b * sy) / det, y: -(a * sy - c * sx) / det }
  })
  const mean = (values: readonly number[]) => values.reduce((s, v) => s + v, 0) / values.length
  const dx = mean(tiles.map((one) => one.x_px)) - mean(truth.map((one) => one.x))
  const dy = mean(tiles.map((one) => one.y_px)) - mean(truth.map((one) => one.y))
  return tiles.map((one, i) =>
    Math.hypot(one.x_px - (truth[i]?.x ?? 0) - dx, one.y_px - (truth[i]?.y ?? 0) - dy),
  )
}

/** A stitched image's size, pixels, as its pyramid's descriptor says it. */
export async function sizeOf(
  service: Service,
  stitched: string,
): Promise<{ width: number; height: number; tile: number; overlap: number }> {
  const answer = await fetch(
    `${service.url}${API_PREFIX}/captures/${stitched}/artifacts/mosaic.dzi`,
  )
  expect(answer.ok, `${stitched}'s mosaic.dzi: ${answer.status}`).toBe(true)
  const xml = await answer.text()
  const number = (name: string) => Number(new RegExp(`${name}="(\\d+)"`).exec(xml)?.[1])
  return {
    width: number('Width'),
    height: number('Height'),
    tile: number('TileSize'),
    overlap: number('Overlap'),
  }
}

// The stitched image's light, judged.

/** What the judge found of one tile: its light over its frame's, cell by cell. */
export interface TileLight {
  readonly tile: number
  /** Its cells' ratio's median, and their least and most over it. */
  readonly median: number
  readonly least: number
  readonly most: number
  /** The least and most over their median of the same ratio, the optics' light not divided out. */
  readonly plainLeast: number
  readonly plainMost: number
  /** How many of its cells were judged. */
  readonly cells: number
  /** Where its least and its most are, the corner of each's cell, in pixels of the frame. */
  readonly leastAt: readonly [number, number]
  readonly mostAt: readonly [number, number]
}

/**
 * How even each cell must be against its tile's: within 2.5 %, for the JPEGs' noise and a tile
 * placed to the nearest pixel. A vignette left in would take a quarter of the light at the
 * corners, and a speck of dust up to 14 % at its middle (the truths).
 */
export const EVEN = 0.025

/** How alike the tiles' light must be, each's median against theirs: within 1 %. */
export const SAME = 0.01

/**
 * The stitched image's light, tile by tile, against each tile's frame as its preview shows it,
 * the light the camera's optics truly take away divided out: judged by the page, which decodes
 * the JPEGs, as Checkpoint C judges the live view. The preview keeps everything the camera saw
 * (P1.24): the vignette, the light's unevenness, the dust, and the sensor's offset, the darks'
 * mean. The stitch took them out, through the set the checkpoint took (P4.03's develop). So, in
 * linear light, the stitched image over the preview less its offset, divided by the light the
 * truths say reaches each site of the sensor, is the same everywhere in a tile where the stitch
 * took out just what the optics took: no vignette and no dust. And it is the same from tile to
 * tile, where the tiles meet too: no seam. Cells of 40 pixels, in green, too dark or clipped ones
 * left out; so are the two pixels at each tile's edges, and the stitched image's outermost
 * pixel, where the stitched image is brighter wherever a tile's edge is its outline, as a tile
 * covers its pixels there in part (P4.10's notes, Left). A seam is where another tile begins,
 * within a tile's frame, not at its edge: it is judged.
 */
export async function lightOf(
  page: Page,
  service: Service,
  judged: { scan: string; stitched: string; tiles: readonly Tile[]; calibrated: Calibrated },
): Promise<TileLight[]> {
  const size = await sizeOf(service, judged.stitched)
  const optics = (await truths(service)).camera
  const said = (await page.evaluate(
    `(${LIGHT})(${JSON.stringify({
      prefix: API_PREFIX,
      scan: judged.scan,
      stitched: judged.stitched,
      tiles: judged.tiles,
      size,
      optics,
      black: judged.calibrated.black / judged.calibrated.full,
    })})`,
  )) as TileLight[] | string
  if (typeof said === 'string') throw new Error(`the stitched image couldn't be judged: ${said}`)
  return said
}

/**
 * The empty slide's light, as its capture's preview shows it, judged as `lightOf` judges a tile
 * with nothing stitched over it: the preview less its offset, divided by the light the truths say
 * reaches each site. Even, the truths' light explains what the camera saw, and the judge may
 * divide it out of a tile; the same left in shows the vignette and the dust that the stitched
 * image must not.
 */
export async function emptyLight(
  page: Page,
  service: Service,
  calibrated: Calibrated,
): Promise<TileLight> {
  const optics = (await truths(service)).camera
  const said = (await page.evaluate(
    `(${LIGHT})(${JSON.stringify({
      prefix: API_PREFIX,
      scan: calibrated.empty,
      stitched: null,
      tiles: [{ tile: -1, frame: 0, x_px: 0, y_px: 0 }],
      size: null,
      optics,
      black: calibrated.black / calibrated.full,
    })})`,
  )) as TileLight[] | string
  if (typeof said === 'string') throw new Error(`the empty slide couldn't be judged: ${said}`)
  expect(said.length).toBe(1)
  return said[0] as TileLight
}

/**
 * The page's judgement of the stitched image's light, `TileLight`s, or why not; or, where there
 * is no stitched image, of the one frame's light alone, as if a stitched image of 1 were over it.
 */
const LIGHT = `async ({ prefix, scan, stitched, tiles, size, optics, black }) => {
  try {
    const decoded = async (url) => {
      const answer = await fetch(url)
      if (!answer.ok) throw new Error(url + ': ' + answer.status)
      return createImageBitmap(await answer.blob())
    }
    const linear = new Float64Array(256).map((_, i) => {
      const c = i / 255
      return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4
    })
    const preview = await decoded(prefix + '/captures/' + scan + '/frames/' + tiles[0].frame + '/preview')
    const W = preview.width
    const H = preview.height
    // Where there is no stitched image, one of 1 everywhere, the frame's size.
    const whole = size ?? { width: W + 2, height: H + 2, tile: W, overlap: 0 }
    const level = Math.ceil(Math.log2(Math.max(whole.width, whole.height)))
    // The light that reaches each site, as the simulated camera's optics let it through
    // (tetera-sim-camera's light.rs and dust.rs): the vignette, the light's unevenness, the specks.
    const through = new Float64Array(W * H)
    for (let y = 0; y < H; y += 1) {
      for (let x = 0; x < W; x += 1) {
        const u = (2 * (x + 0.5)) / W - 1
        const v = (2 * (y + 0.5)) / H - 1
        let f = (1 - (optics.vignetting * (u * u + v * v)) / 2) *
          (1 + optics.light_unevenness * (0.6 * u - 0.3 * v + 0.1 * u * v))
        for (const s of optics.optics_dust) {
          const dx = x - s.centre[0]
          const dy = y - s.centre[1]
          f *= 1 - s.depth * Math.exp(-(dx * dx + dy * dy) / (2 * s.radius * s.radius))
        }
        through[y * W + x] = f
      }
    }
    const CELL = 40
    const spread = (values) => {
      const sorted = [...values].map((value, i) => [value, i]).sort((a, b) => a[0] - b[0])
      const median = sorted[Math.floor(sorted.length / 2)][0]
      const [least, leastOf] = sorted[0]
      const [most, mostOf] = sorted[sorted.length - 1]
      return { median, least: least / median, most: most / median, leastOf, mostOf }
    }
    // The pixels at each tile's edges left out.
    const RIM = 2
    const found = []
    for (const one of tiles) {
      // Where there is no stitched image, the frame lies inside its outermost pixel.
      const x0 = stitched === null ? 1 : Math.round(one.x_px)
      const y0 = stitched === null ? 1 : Math.round(one.y_px)
      const region = new OffscreenCanvas(W, H)
      const drawn = region.getContext('2d')
      if (stitched === null) {
        drawn.fillStyle = '#fff'
        drawn.fillRect(0, 0, W, H)
      } else {
        const columns = [Math.floor(x0 / whole.tile), Math.floor((x0 + W - 1) / whole.tile)]
        const rows = [Math.floor(y0 / whole.tile), Math.floor((y0 + H - 1) / whole.tile)]
        for (let r = rows[0]; r <= rows[1]; r += 1) {
          for (let c = columns[0]; c <= columns[1]; c += 1) {
            if (c * whole.tile >= whole.width || r * whole.tile >= whole.height) continue
            const part = await decoded(prefix + '/captures/' + stitched + '/artifacts/mosaic_files/' + level + '/' + c + '_' + r + '.jpeg')
            const left = c * whole.tile - (c > 0 ? whole.overlap : 0) - x0
            const top = r * whole.tile - (r > 0 ? whole.overlap : 0) - y0
            drawn.drawImage(part, left, top)
          }
        }
      }
      const mosaic = drawn.getImageData(0, 0, W, H).data
      const own = new OffscreenCanvas(W, H)
      const ownDrawn = own.getContext('2d')
      ownDrawn.drawImage(await decoded(prefix + '/captures/' + scan + '/frames/' + one.frame + '/preview'), 0, 0)
      const seen = ownDrawn.getImageData(0, 0, W, H).data
      const ratios = []
      const plain = []
      const corners = []
      for (let cy = 0; cy < Math.floor(H / CELL); cy += 1) {
        for (let cx = 0; cx < Math.floor(W / CELL); cx += 1) {
          let m = 0
          let p = 0
          let q = 0
          let n = 0
          let clipped = false
          for (let y = cy * CELL; y < (cy + 1) * CELL; y += 1) {
            const Y = y0 + y
            if (Y < 1 || Y > whole.height - 2 || y < RIM || y >= H - RIM) continue
            for (let x = cx * CELL; x < (cx + 1) * CELL; x += 1) {
              const X = x0 + x
              if (X < 1 || X > whole.width - 2 || x < RIM || x >= W - RIM) continue
              const i = (y * W + x) * 4
              if ((stitched !== null && mosaic[i + 1] >= 254) || seen[i + 1] >= 254) clipped = true
              const light = linear[seen[i + 1]] - black
              m += linear[mosaic[i + 1]]
              p += light
              q += light / through[y * W + x]
              n += 1
            }
          }
          // Too dark a cell is mostly the JPEGs' noise; a clipped one says nothing of its light.
          if (clipped || n < (CELL * CELL) / 2 || p / n < 0.02) continue
          ratios.push(m / q)
          plain.push(m / p)
          corners.push([cx * CELL, cy * CELL])
        }
      }
      if (ratios.length === 0) return 'tile ' + one.tile + ' had no cell to judge'
      const judged = spread(ratios)
      const unjudged = spread(plain)
      found.push({
        tile: one.tile,
        median: judged.median,
        least: judged.least,
        most: judged.most,
        plainLeast: unjudged.least,
        plainMost: unjudged.most,
        cells: ratios.length,
        leastAt: corners[judged.leastOf],
        mostAt: corners[judged.mostOf],
      })
    }
    return found
  } catch (error) {
    return String(error)
  }
}`

/** A tile's light as a test failing says it. */
export const lightSaid = (one: TileLight) =>
  `tile ${one.tile}: ${one.cells} cells from ${pct(one.least - 1)} at ${one.leastAt.join(', ')} to ${pct(one.most - 1)} at ${one.mostAt.join(', ')} of their median, ${one.median.toFixed(4)}; ${pct(one.plainLeast - 1)} to ${pct(one.plainMost - 1)} with the optics' light left in`

/** A share as a signed percentage, to a tenth. */
export const pct = (share: number) => `${share >= 0 ? '+' : ''}${(share * 100).toFixed(1)} %`

// Downloads, read.

/** The names of a ZIP's entries, and each's size, from its central directory. */
export function zipEntries(zip: Buffer): { name: string; size: number }[] {
  let end = zip.length - 22
  while (end >= 0 && zip.readUInt32LE(end) !== 0x06054b50) end -= 1
  expect(end, 'the ZIP’s end of its central directory').toBeGreaterThanOrEqual(0)
  const count = zip.readUInt16LE(end + 10)
  let at = zip.readUInt32LE(end + 16)
  const entries: { name: string; size: number }[] = []
  for (let i = 0; i < count; i += 1) {
    expect(zip.readUInt32LE(at), `the ZIP's entry ${i}`).toBe(0x02014b50)
    const [name, extra, comment] = [
      zip.readUInt16LE(at + 28),
      zip.readUInt16LE(at + 30),
      zip.readUInt16LE(at + 32),
    ]
    entries.push({
      name: zip.toString('utf8', at + 46, at + 46 + name),
      size: zip.readUInt32LE(at + 24),
    })
    at += 46 + name + extra + comment
  }
  return entries
}

/** A JPEG's size, pixels, from its frame's header; undefined if it isn't a JPEG. */
export function jpegSize(jpeg: Buffer): { width: number; height: number } | undefined {
  if (jpeg.readUInt16BE(0) !== 0xffd8) return undefined
  let at = 2
  while (at + 9 < jpeg.length) {
    if (jpeg[at] !== 0xff) return undefined
    const marker = jpeg[at + 1] ?? 0
    if (marker >= 0xc0 && marker <= 0xc3) {
      return { width: jpeg.readUInt16BE(at + 7), height: jpeg.readUInt16BE(at + 5) }
    }
    at += 2 + jpeg.readUInt16BE(at + 2)
  }
  return undefined
}

/**
 * The overview's size for a stitched image of `size`: the largest level of its pyramid no side of
 * which is over 2,048 pixels, each level half the one above, rounded up (P4.04).
 */
export function overviewOf(size: { width: number; height: number }): {
  width: number
  height: number
} {
  let [width, height] = [size.width, size.height]
  while (width > 2048 || height > 2048) {
    width = Math.ceil(width / 2)
    height = Math.ceil(height / 2)
  }
  return { width, height }
}
