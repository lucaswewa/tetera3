/**
 * What each of the wizard's tasks needs (P3.09): whether the service serves what it runs, and
 * whether its calibration is done, missing or stale, judged from the records and from the
 * instrument as the app sees it now; and what each calibration found, in words. Pure, so it is
 * tested without a page.
 */
import {
  currentVersion,
  sameCamera,
  sameFormat,
  sameStage,
  setFor,
  type CameraNow,
  type End,
  type Records,
  type StageId,
} from './records'
import { TASKS, type WizardTask } from './wizard'

/** The Things each task runs, without which it isn't offered. */
export const RUNS: Readonly<Record<WizardTask, readonly string[]>> = {
  'z-direction': ['stage', 'z_direction'],
  range: ['stage', 'range_of_motion', 'recentre'],
  camera: ['camera', 'camera_calibration'],
  mapping: ['camera', 'stage', 'camera_stage_mapping'],
}

/** Each task's name, as a step's title and a list say it. */
export const TASK_NAMES: Readonly<Record<WizardTask, string>> = {
  'z-direction': 'The stage’s z direction',
  range: 'The stage’s range',
  camera: 'The camera',
  mapping: 'Camera to stage',
}

/** Where a task's calibration stands. */
export type Need =
  /** Made, and of the instrument as it is now. */
  | 'done'
  /** Not made yet, or in part. */
  | 'missing'
  /** Made of the instrument as it was: another stage, or the camera set up otherwise. */
  | 'stale'
  /** The service doesn't serve what the task runs. */
  | 'unserved'

/** A task's state: where its calibration stands, and why, in a sentence. */
export interface TaskState {
  readonly need: Need
  readonly why: string
}

/** The instrument, as the app sees it now. */
export interface Instrument {
  /** The Things the service serves. */
  readonly served: ReadonlySet<string>
  /** The stage, from its capabilities; none until they are read. */
  readonly stage: StageId | undefined
  /** Whether the stage's z is inverted now: its `axis_inverted.z`; none until it is read. */
  readonly zInverted: boolean | undefined
  /** The camera, from its capabilities and mode; none until they are read. */
  readonly camera: CameraNow | undefined
}

/** Whether a task's calibration is to be made: missing or stale. */
export function needed(state: TaskState): boolean {
  return state.need === 'missing' || state.need === 'stale'
}

const missing = (why: string): TaskState => ({ need: 'missing', why })
const stale = (why: string): TaskState => ({ need: 'stale', why })
const done = (why: string): TaskState => ({ need: 'done', why })

function stageTask(task: 'z-direction' | 'range', records: Records, now: Instrument): TaskState {
  const record = records.stage
  if (record === undefined) {
    return missing(
      task === 'range' ? 'The range isn’t measured yet.' : 'The z direction isn’t confirmed yet.',
    )
  }
  if (now.stage !== undefined && !sameStage(record.stage, now.stage)) {
    return stale('It was measured on another stage, or one that travels otherwise.')
  }
  if (task === 'range') {
    return record.range === null
      ? missing('The range isn’t measured yet.')
      : done('The range is measured.')
  }
  const z = record.z_direction
  if (z === null) return missing('The z direction isn’t confirmed yet.')
  if (now.zInverted !== undefined && now.zInverted !== z.inverted) {
    return stale('The stage’s z is turned otherwise than was confirmed.')
  }
  return done('The z direction is confirmed.')
}

function cameraTask(records: Records, now: Instrument): TaskState {
  const record = records.camera
  if (record === undefined) return missing('The camera isn’t calibrated yet.')
  if (now.camera !== undefined && !sameCamera(record.setup, now.camera)) {
    return stale('It was calibrated with another camera, or the camera set up otherwise.')
  }
  if (now.served.has('background_detection')) {
    const background = records.background
    if (background === undefined) return missing('The empty view isn’t measured yet.')
    if (now.camera !== undefined && !sameCamera(background.setup, now.camera)) {
      return stale('The empty view was measured with the camera set up otherwise.')
    }
  }
  const version = currentVersion(setFor(records.sets, record.setup))
  if (now.served.has('flat') && version?.flat == null) {
    return missing('No flat is taken for the camera as it was calibrated.')
  }
  if (now.served.has('dark')) {
    if (version === undefined || version.darks.length === 0) {
      return missing('No darks are taken for the camera as it was calibrated.')
    }
    if (version.flat !== null && version.flat.dark === null) {
      return missing('The flat waits for a dark of its exposure.')
    }
  }
  return done('The camera is calibrated.')
}

function mappingTask(records: Records, now: Instrument): TaskState {
  const record = records.mapping
  if (record === undefined) return missing('The camera isn’t mapped to the stage yet.')
  // A mapping follows the binning and region, scaled (P3.02).
  if (now.camera !== undefined && !sameFormat(record.setup, now.camera)) {
    return stale('It was mapped with another camera, or in another mode or pixel format.')
  }
  return done('The camera is mapped to the stage.')
}

/** Where `task`'s calibration stands, from `records`, on the instrument as it is `now`. */
export function taskState(task: WizardTask, records: Records, now: Instrument): TaskState {
  if (!RUNS[task].every((thing) => now.served.has(thing))) {
    return { need: 'unserved', why: 'This microscope doesn’t serve what it runs.' }
  }
  switch (task) {
    case 'z-direction':
    case 'range':
      return stageTask(task, records, now)
    case 'camera':
      return cameraTask(records, now)
    case 'mapping':
      return mappingTask(records, now)
  }
}

/** Each task's state. */
export function taskStates(records: Records, now: Instrument): Record<WizardTask, TaskState> {
  return Object.fromEntries(TASKS.map((task) => [task, taskState(task, records, now)])) as Record<
    WizardTask,
    TaskState
  >
}

/** A length in µm, as people read it: to a tenth below 100, whole above. */
export function formatUm(um: number): string {
  const text = Math.abs(um) < 100 ? um.toFixed(1) : um.toFixed(0)
  return `${/^-0(\.0)?$/.test(text) ? text.slice(1) : text.replace('-', '\u2212')} µm`
}

/** A number to `digits` decimals, its minus a minus. */
export function formatNumber(value: number, digits: number): string {
  const text = value.toFixed(digits)
  return /^-0(\.0+)?$/.test(text) ? text.slice(1) : text.replace('-', '\u2212')
}

/** How a time is written: the browser's own locale and zone, unless a test fixes them. */
export interface TimeFormat {
  readonly locale?: string | undefined
  readonly timeZone?: string | undefined
}

/** A moment in RFC 3339, as the reader's clock shows it, or as given if it isn't one. */
export function formatTime(moment: string, { locale, timeZone }: TimeFormat = {}): string {
  const date = new Date(moment)
  if (Number.isNaN(date.getTime())) return moment
  return new Intl.DateTimeFormat(locale, {
    dateStyle: 'medium',
    timeStyle: 'short',
    timeZone,
  }).format(date)
}

/** How an end was found, as said beside it: an end found at a limit is said to be one. */
export function endWords(end: End): string {
  switch (end.found) {
    case 'image':
      return formatUm(end.at_um)
    case 'travel':
      return `${formatUm(end.at_um)}, the stage’s limit of travel, not its end`
    case 'bound':
      return `${formatUm(end.at_um)}, the search’s bound, not the stage’s end`
  }
}

/** What the workflows of the camera's calibration are called, in its steps. */
const STEP_NAMES: Readonly<Record<string, string>> = {
  white_balance: 'White balance',
  flat: 'Flat',
  background_detection: 'Empty view',
}

/** Why a step of the camera's calibration was skipped, in words. */
const SKIPPED: Readonly<Record<string, string>> = {
  not_registered: 'skipped: this microscope doesn’t serve it',
  monochrome: 'skipped: the camera is monochrome',
}

/** What `task`'s calibration found, a line each, from `records`; none while it isn't made. */
export function findings(task: WizardTask, records: Records): string[] {
  switch (task) {
    case 'z-direction': {
      const z = records.stage?.z_direction
      if (z === undefined || z === null) return []
      return [
        `A move up went ${z.seen}.`,
        z.inverted ? 'The stage’s z is inverted.' : 'The stage’s z isn’t inverted.',
      ]
    }
    case 'range': {
      const range = records.stage?.range
      if (range === undefined || range === null) return []
      const lines = (['x', 'y'] as const).map((axis) => {
        const r = range[axis]
        return `${axis}: from ${endWords(r.min)} to ${endWords(r.max)}; ${formatUm(r.travel_um)} of travel.`
      })
      if (range.recentred !== null) lines.push('The stage was brought back to the middle.')
      return lines
    }
    case 'camera': {
      const camera = records.camera
      if (camera === undefined) return []
      const { exposure, gain } = camera.exposure
      const settled =
        gain === null
          ? `Exposure ${formatNumber(exposure, 2)} ms.`
          : `Exposure ${formatNumber(exposure, 2)} ms, gain ${formatNumber(gain, 2)}.`
      const steps = camera.steps.map((step) => {
        const name = STEP_NAMES[step.workflow] ?? step.workflow
        if (step.outcome === 'skipped') return `${name}: ${SKIPPED[step.reason] ?? 'skipped'}.`
        return step.summary === '' ? `${name}: done.` : `${name}: ${step.summary}`
      })
      // Its set as it is now: the flat's summary was said before its dark was taken.
      const version = currentVersion(setFor(records.sets, camera.setup))
      const darks = version?.darks.length ?? 0
      const taken = darks === 0 ? [] : [darks === 1 ? 'One master dark.' : `${darks} master darks.`]
      const flat = version?.flat
      if (flat !== undefined && flat !== null) {
        taken.push(
          flat.dark === null
            ? `The flat waits for a dark at ${formatNumber(flat.exposure_ms, 2)} ms.`
            : 'The flat applies, with its dark.',
        )
      }
      return [settled, ...steps, ...taken]
    }
    case 'mapping': {
      const mapping = records.mapping
      if (mapping === undefined) return []
      const g = mapping.geometry
      const out = mapping.moves.filter((move) => move.left_out !== null)
      const unsure = out.filter((move) => move.left_out === 'unsure').length
      const play = out.length - unsure
      const lines = [
        `A pixel is ${formatNumber(g.pixel_um, 3)} µm on the stage.`,
        `The image is turned ${formatNumber(g.rotation_deg, 1)}° against the stage${
          g.mirrored ? ', and mirrored' : ''
        }.`,
        `The fit is within ${formatNumber(mapping.residual, 2)} px.`,
      ]
      if (unsure > 0) {
        lines.push(
          `${unsure === 1 ? 'One move was' : `${unsure} moves were`} left out: the image’s shift was unsure.`,
        )
      }
      if (play > 0) {
        lines.push(
          `${play === 1 ? 'One move was' : `${play} moves were`} left out: it took up the stage’s play.`,
        )
      }
      return lines
    }
  }
}

/** When `task`'s calibration was made, from `records`; none while it isn't. */
export function madeAt(task: WizardTask, records: Records): string | undefined {
  switch (task) {
    case 'z-direction':
      return records.stage?.z_direction?.made
    case 'range':
      return records.stage?.range?.made
    case 'camera':
      return records.camera?.made
    case 'mapping':
      return records.mapping?.made
  }
}
