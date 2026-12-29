// The calibrations' records as the wizard reads them (P3.09): each read as the service writes
// it; one of another version, or that doesn't read as its type, missing; the stage judged by its
// model, step and travel, to half a step; the camera by its model, serial and mode; and a set
// found by its setup, whatever the order of its keys.
import { describe, expect, it } from 'vitest'
import {
  cameraNowOf,
  currentVersion,
  parseRecord,
  sameCamera,
  sameSetup,
  sameStage,
  setFor,
  stageIdOf,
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

  it('finds its set by its whole setup, whatever the order of its keys', () => {
    const sets = parseRecord('sets', kept(setsRecord()))
    const reordered = Object.fromEntries(Object.entries(setup()).reverse()) as Setup
    expect(sameSetup(reordered, setup() as Setup)).toBe(true)
    expect(setFor(sets, reordered)?.id).toBe(1)
    expect(setFor(sets, setup(0, 2) as Setup)).toBeUndefined()
    expect(setFor(undefined, reordered)).toBeUndefined()
  })
})
