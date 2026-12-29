// The calibrations' records as the wizard reads them (P3.09): each read as the service writes
// it; one of another version, or that doesn't read as its type, missing; the stage judged by its
// model, step and travel, to half a step; the camera by its model, serial and mode; and a set
// found by its setup, whatever the order of its keys.
import { describe, expect, it } from 'vitest'
import { RUNS, findings, taskStates, type Instrument } from './needs'
import {
  OWNERS,
  RECORDS,
  cameraNowOf,
  currentVersion,
  parseRecord,
  sameCamera,
  sameFormat,
  sameSetup,
  sameStage,
  setFor,
  stageIdOf,
  type Kept,
  type Records,
  type Setup,
} from './records'
import {
  CAMERA_CAPABILITIES,
  STAGE_CAPABILITIES,
  STAGE_ID,
  backgroundRecord,
  cameraRecord,
  mappingRecord,
  setsRecord,
  setup,
  stageRecord,
  config,
} from './testing'

const kept = (values: unknown, version = 1) => ({
  version,
  values: values as Record<string, unknown>,
})

describe('the records', () => {
  it('read each as the service writes it', () => {
    const stage = parseRecord('stage', kept(stageRecord({ maxX: 'bound' })))
    expect(stage?.stage).toEqual(STAGE_ID)
    expect(stage?.range?.x.max).toEqual({ at_um: 600, found: 'bound' })
    expect(stage?.range?.recentred).toBe('2026-12-29T09:12:00Z')
    expect(stage?.z_direction).toEqual({
      made: '2026-12-29T09:00:00Z',
      seen: 'up',
      was_inverted: false,
      inverted: false,
    })
    const camera = parseRecord('camera', kept(cameraRecord()))
    expect(camera?.exposure).toEqual({ exposure: 25, gain: 1.5 })
    expect(camera?.steps.map((step) => step.outcome)).toEqual(['ran', 'ran', 'skipped'])
    expect(camera?.setup.mode).toBe(0)
    expect(parseRecord('background', kept(backgroundRecord()))?.made).toBe('2026-12-29T09:21:00Z')
    const mapping = parseRecord('mapping', kept(mappingRecord()))
    expect(mapping?.geometry.pixel_um).toBe(0.5)
    expect(mapping?.moves.map((move) => move.left_out)).toEqual([null, 'unsure'])
    const sets = parseRecord('sets', kept(setsRecord({ darks: 2, flat: 'waiting' })))
    expect(currentVersion(sets?.sets[0])?.darks).toHaveLength(2)
    expect(currentVersion(sets?.sets[0])?.flat?.dark).toBeNull()
  })

  it('read a stage with nothing measured yet, and parts left out as none', () => {
    const stage = parseRecord('stage', kept({ stage: STAGE_ID, range: null, backlash: null }))
    expect(stage).toEqual({ stage: STAGE_ID, range: null, z_direction: null })
  })

  it('count one of another version, none, or one that doesn’t read as its type, as missing', () => {
    expect(parseRecord('stage', kept(stageRecord(), 2))).toBeUndefined()
    expect(parseRecord('stage', null)).toBeUndefined()
    expect(parseRecord('stage', undefined)).toBeUndefined()
    expect(parseRecord('stage', kept({ stage: { model: 'A stage' } }))).toBeUndefined()
    const broken = { ...stageRecord(), z_direction: { made: 'now', seen: 'sideways' } }
    expect(parseRecord('stage', kept(broken))).toBeUndefined()
    expect(parseRecord('camera', kept({ ...cameraRecord(), steps: [{ workflow: 'flat' }] }))).toBe(
      undefined,
    )
    const mapping = mappingRecord()
    expect(
      parseRecord('mapping', kept({ ...mapping, moves: [{ axis: 'x', run: 0, left_out: 'odd' }] })),
    ).toBeUndefined()
    expect(parseRecord('sets', kept({ sets: 'none' }))).toBeUndefined()
  })
})

describe('the stage', () => {
  const now = stageIdOf(STAGE_CAPABILITIES)!

  it('is judged by its capabilities: its model, its step and each axis’s length of travel', () => {
    expect(now).toEqual(STAGE_ID)
    expect(sameStage(STAGE_ID, now)).toBe(true)
    expect(sameStage({ ...STAGE_ID, model: 'Another stage' }, now)).toBe(false)
    expect(sameStage({ ...STAGE_ID, step_um: 0.2 }, now)).toBe(false)
  })

  it('travels as far to within half a step', () => {
    const travel = (x: number) => ({ ...STAGE_ID, travel_um: { ...STAGE_ID.travel_um, x } })
    expect(sameStage(travel(20_000.04), now)).toBe(true)
    expect(sameStage(travel(19_999.96), now)).toBe(true)
    expect(sameStage(travel(20_000.06), now)).toBe(false)
  })

  it('has no travel along an axis its capabilities leave out', () => {
    const axes = STAGE_CAPABILITIES.axes.filter((axis) => axis.axis !== 'z')
    expect(stageIdOf({ ...STAGE_CAPABILITIES, axes })?.travel_um.z).toBe(0)
    expect(stageIdOf({ model: 'A stage' })).toBeUndefined()
  })
})

describe('the camera', () => {
  it('is judged by its model, serial and mode', () => {
    const now = cameraNowOf(CAMERA_CAPABILITIES, 0)!
    const made = setup() as Setup
    expect(sameCamera(made, now)).toBe(true)
    expect(sameCamera(made, { ...now, mode: 1 })).toBe(false)
    expect(sameCamera(made, { ...now, serial: 'SIM-0002' })).toBe(false)
    expect(sameCamera(made, { ...now, camera: 'Another camera' })).toBe(false)
    expect(cameraNowOf({ model: 'A camera' }, 0)).toEqual({
      camera: 'A camera',
      serial: null,
      mode: 0,
    })
    expect(cameraNowOf(CAMERA_CAPABILITIES, undefined)).toBeUndefined()
  })

  it('is judged by its format, binning and region too, where its configuration is served', () => {
    const made = setup() as Setup
    const now = cameraNowOf(CAMERA_CAPABILITIES, 0, config())!
    expect(now.applied).toEqual({ format: setup().format, binning: setup().binning, roi: null })
    expect(sameCamera(made, now)).toBe(true)
    const binned = cameraNowOf(CAMERA_CAPABILITIES, 0, config(2))!
    expect(sameCamera(made, binned)).toBe(false)
    expect(sameFormat(made, binned)).toBe(true)
    const roi = { x: 0, y: 0, width: 640, height: 480 }
    const region = cameraNowOf(CAMERA_CAPABILITIES, 0, { ...config(), roi })!
    expect(sameCamera(made, region)).toBe(false)
    expect(sameFormat(made, region)).toBe(true)
    const mono = cameraNowOf(CAMERA_CAPABILITIES, 0, config(1, { kind: 'mono8' }))!
    expect(sameFormat(made, mono)).toBe(false)
    expect(sameCamera(made, mono)).toBe(false)
    // The order of a format's keys is no part of it.
    const reordered = cameraNowOf(
      CAMERA_CAPABILITIES,
      0,
      config(1, { pattern: 'RGGB', kind: 'bayer8' }),
    )!
    expect(sameCamera(made, reordered)).toBe(true)
    // Where it isn't served, the camera is judged by what is.
    expect(cameraNowOf(CAMERA_CAPABILITIES, 0, undefined)?.applied).toBeUndefined()
    expect(sameCamera(made, cameraNowOf(CAMERA_CAPABILITIES, 0)!)).toBe(true)
  })

  it('finds its set by its whole setup, whatever the order of its keys', () => {
    const sets = parseRecord('sets', kept(setsRecord()))
    const reordered = Object.fromEntries(Object.entries(setup()).reverse()) as Setup
    expect(sameSetup(reordered, setup() as Setup)).toBe(true)
    expect(setFor(sets, reordered)?.id).toBe(1)
    expect(setFor(sets, setup(0, 2) as Setup)).toBeUndefined()
    expect(setFor(undefined, reordered)).toBeUndefined()
  })
})

/**
 * The records a server wrote, as a run of every calibration on the simulator left them in its
 * settings store (P3.09's notes), kept for the end-to-end tests' seeds: each by its owner.
 */
const WRITTEN = Object.fromEntries(
  Object.entries(
    import.meta.glob<string>('../../../e2e/features/calibration-wizard/records/*.json', {
      eager: true,
      query: '?raw',
      import: 'default',
    }),
  ).map(([path, text]) => [path.replace(/^.*\/(.+)\.json$/, '$1'), JSON.parse(text) as unknown]),
)

/** The simulated instrument the records were made on, as its server described it. */
const SIMULATED_STAGE = {
  model: 'Tetera simulated stage (grblHAL-like)',
  axes: [
    { axis: 'x', travel: { min: -50000, max: 50000 } },
    { axis: 'y', travel: { min: -37500, max: 37500 } },
    { axis: 'z', travel: { min: -5000, max: 5000 } },
  ],
  resolution: 0.3125,
}
const SIMULATED_CAMERA = { model: 'Tetera simulated camera', serial: null }
const SIMULATED_CONFIG = {
  mode: 0,
  format: { kind: 'bayer16', pattern: 'RGGB', significant_bits: 12 },
  binning: { x: 1, y: 1 },
  roi: null,
}

describe('the records a server wrote', () => {
  it('read as their types, of the instrument they were made on', () => {
    const records = Object.fromEntries(
      RECORDS.map((name) => [name, parseRecord(name, WRITTEN[OWNERS[name]] as Kept)]),
    ) as unknown as Records
    for (const name of RECORDS) expect(records[name], name).toBeDefined()
    expect(records.stage?.z_direction).toMatchObject({ seen: 'down', inverted: true })
    expect(records.stage?.range?.x.max.found).toBe('image')
    expect(records.camera?.steps.map((step) => step.workflow)).toEqual([
      'white_balance',
      'flat',
      'background_detection',
    ])
    const now: Instrument = {
      served: new Set(Object.values(RUNS).flat().concat(['white_balance', 'flat', 'dark'])),
      stage: stageIdOf(SIMULATED_STAGE),
      zInverted: (WRITTEN.stage as { values: { axis_inverted: { z: boolean } } }).values
        .axis_inverted.z,
      camera: cameraNowOf(SIMULATED_CAMERA, 0, SIMULATED_CONFIG),
    }
    expect(sameStage(records.stage!.stage, now.stage!)).toBe(true)
    const states = taskStates(records, {
      ...now,
      served: new Set([...now.served, 'background_detection']),
    })
    expect(Object.values(states).map((state) => state.need)).toEqual([
      'done',
      'done',
      'done',
      'done',
    ])
    expect(findings('mapping', records)[0]).toBe('A pixel is 0.240 µm on the stage.')
  })
})
