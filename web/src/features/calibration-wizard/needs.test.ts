// What each of the wizard's tasks needs (P3.09): not offered where the service doesn't serve
// what it runs; missing, stale or done, from the records and the instrument now; and what each
// calibration found, in words, an end found at a limit said to be one.
import { describe, expect, it } from 'vitest'
import { findings, formatUm, needed, taskState, taskStates, type Instrument } from './needs'
import {
  RECORDS,
  cameraNowOf,
  parseRecord,
  stageIdOf,
  type RecordName,
  type Records,
} from './records'
import {
  CAMERA_CAPABILITIES,
  STAGE_CAPABILITIES,
  WORKFLOWS,
  everyRecord,
  setsRecord,
  stageRecord,
  config,
} from './testing'

/** The records as the wizard reads them, from what the service keeps. */
function records(kept: Partial<Record<RecordName, unknown>> = everyRecord()): Records {
  return Object.fromEntries(
    RECORDS.map((name) => [
      name,
      kept[name] === undefined
        ? undefined
        : parseRecord(name, { version: 1, values: kept[name] as Record<string, unknown> }),
    ]),
  ) as Records
}

/** The instrument now: every Thing served, as the test's records were made, unless told. */
function now(parts: Partial<Instrument> & { serve?: readonly string[] } = {}): Instrument {
  return {
    served: new Set(['stage', 'camera', ...(parts.serve ?? WORKFLOWS)]),
    stage: stageIdOf(STAGE_CAPABILITIES),
    zInverted: false,
    camera: cameraNowOf(CAMERA_CAPABILITIES, 0),
    ...parts,
  }
}

describe('each task', () => {
  it('is done where every record is made, of the instrument as it is', () => {
    const states = taskStates(records(), now())
    expect(Object.values(states).map((state) => state.need)).toEqual([
      'done',
      'done',
      'done',
      'done',
    ])
    expect(Object.values(states).some(needed)).toBe(false)
  })

  it('isn’t offered where the service doesn’t serve what it runs', () => {
    const served = now({ serve: ['z_direction', 'range_of_motion', 'camera_calibration'] })
    const states = taskStates(records(), served)
    expect(states['z-direction'].need).toBe('done')
    expect(states.range.need).toBe('unserved')
    expect(states.camera.need).toBe('done')
    expect(states.mapping.need).toBe('unserved')
    expect(needed(states.range)).toBe(false)
  })

  it('is missing on a service with nothing calibrated', () => {
    const states = taskStates(records({}), now())
    expect(Object.values(states).map((state) => state.need)).toEqual([
      'missing',
      'missing',
      'missing',
      'missing',
    ])
    expect(states['z-direction'].why).toBe('The z direction isn’t confirmed yet.')
    expect(states.camera.why).toBe('The camera isn’t calibrated yet.')
  })
})

describe('the stage’s tasks', () => {
  it('are missing each part its record lacks', () => {
    const kept = records({ ...everyRecord(), stage: stageRecord({ range: false, z: null }) })
    expect(taskState('range', kept, now()).need).toBe('missing')
    expect(taskState('z-direction', kept, now()).need).toBe('missing')
  })

  it('are stale on another stage, or one that travels otherwise', () => {
    const other = { ...STAGE_CAPABILITIES, model: 'Another stage' }
    expect(taskState('range', records(), now({ stage: stageIdOf(other) })).need).toBe('stale')
    const longer = {
      ...STAGE_CAPABILITIES,
      axes: STAGE_CAPABILITIES.axes.map((a) =>
        a.axis === 'x' ? { ...a, travel: { min: -10_000, max: 12_000 } } : a,
      ),
    }
    const state = taskState('z-direction', records(), now({ stage: stageIdOf(longer) }))
    expect(state).toEqual({
      need: 'stale',
      why: 'It was measured on another stage, or one that travels otherwise.',
    })
  })

  it('have z stale where the stage’s z is turned otherwise than was confirmed', () => {
    const kept = records({
      ...everyRecord(),
      stage: stageRecord({ z: { seen: 'down', inverted: true } }),
    })
    expect(taskState('z-direction', kept, now({ zInverted: true })).need).toBe('done')
    expect(taskState('z-direction', kept, now({ zInverted: false })).need).toBe('stale')
    // Not judged until it is read.
    expect(taskState('z-direction', kept, now({ zInverted: undefined })).need).toBe('done')
  })
})

describe('the camera’s task', () => {
  it('is stale where the camera is another, or set to another mode', () => {
    expect(
      taskState('camera', records(), now({ camera: cameraNowOf(CAMERA_CAPABILITIES, 1) })).need,
    ).toBe('stale')
    const other = { ...CAMERA_CAPABILITIES, serial: 'SIM-0002' }
    expect(taskState('camera', records(), now({ camera: cameraNowOf(other, 0) })).need).toBe(
      'stale',
    )
    expect(taskState('mapping', records(), now({ camera: cameraNowOf(other, 0) })).need).toBe(
      'stale',
    )
  })

  it('is stale where the camera bins or reads out otherwise, where the mapping holds', () => {
    const binned = now({ camera: cameraNowOf(CAMERA_CAPABILITIES, 0, config(2)) })
    expect(taskState('camera', records(), binned)).toEqual({
      need: 'stale',
      why: 'It was calibrated with another camera, or the camera set up otherwise.',
    })
    expect(taskState('mapping', records(), binned).need).toBe('done')
    const mono = now({ camera: cameraNowOf(CAMERA_CAPABILITIES, 0, config(1, { kind: 'mono8' })) })
    expect(taskState('camera', records(), mono).need).toBe('stale')
    expect(taskState('mapping', records(), mono)).toEqual({
      need: 'stale',
      why: 'It was mapped with another camera, or in another mode or pixel format.',
    })
    // Set as it was calibrated, its configuration served: calibrated.
    const set = now({ camera: cameraNowOf(CAMERA_CAPABILITIES, 0, config()) })
    expect(taskState('camera', records(), set).need).toBe('done')
    expect(taskState('mapping', records(), set).need).toBe('done')
  })

  it('is missing its empty view where the service measures one', () => {
    const kept = records({ ...everyRecord(), background: undefined })
    expect(taskState('camera', kept, now()).need).toBe('done')
    const measured = now({ serve: [...WORKFLOWS, 'background_detection'] })
    expect(taskState('camera', kept, measured)).toEqual({
      need: 'missing',
      why: 'The empty view isn’t measured yet.',
    })
  })

  it('is missing its darks, or a dark for its flat, where the service takes them', () => {
    const none = records({ ...everyRecord(), sets: setsRecord({ darks: 0 }) })
    expect(taskState('camera', none, now()).why).toBe(
      'No darks are taken for the camera as it was calibrated.',
    )
    const waiting = records({ ...everyRecord(), sets: setsRecord({ flat: 'waiting' }) })
    expect(taskState('camera', waiting, now())).toEqual({
      need: 'missing',
      why: 'The flat waits for a dark of its exposure.',
    })
    const noFlat = records({ ...everyRecord(), sets: setsRecord({ flat: 'none' }) })
    expect(taskState('camera', noFlat, now()).need).toBe('missing')
    // A service that takes neither asks for neither.
    const neither = WORKFLOWS.filter((w) => w !== 'dark' && w !== 'flat')
    expect(taskState('camera', none, now({ serve: neither })).need).toBe('done')
    expect(taskState('camera', records({ ...everyRecord(), sets: undefined }), now()).need).toBe(
      'missing',
    )
  })
})

describe('what was found', () => {
  it('says each end of the range, and an end found at a limit to be one', () => {
    const kept = records({ ...everyRecord(), stage: stageRecord({ maxX: 'travel' }) })
    expect(findings('range', kept)).toEqual([
      'x: from \u2212600 µm to 600 µm, the stage’s limit of travel, not its end; 1200 µm of travel.',
      'y: from \u2212500 µm to 500 µm; 1000 µm of travel.',
      'The stage was brought back to the middle.',
    ])
    const bound = records({ ...everyRecord(), stage: stageRecord({ maxX: 'bound' }) })
    expect(findings('range', bound)[0]).toContain('600 µm, the search’s bound, not the stage’s end')
  })

  it('says which way z went, the camera’s exposure and steps, and the mapping’s geometry', () => {
    expect(findings('z-direction', records())).toEqual([
      'A move up went up.',
      'The stage’s z isn’t inverted.',
    ])
    expect(findings('camera', records())).toEqual([
      'Exposure 25.00 ms, gain 1.50.',
      'White balance: Balanced the colours.',
      'Flat: Took a flat at 25 ms.',
      'Empty view: skipped: this microscope doesn’t serve it.',
      'One master dark.',
      'The flat applies, with its dark.',
    ])
    // Its set as it is now, whatever the flat's summary said as it was taken.
    const waiting = records({ ...everyRecord(), sets: setsRecord({ darks: 0, flat: 'waiting' }) })
    expect(findings('camera', waiting).slice(4)).toEqual(['The flat waits for a dark at 25.00 ms.'])
    const none = records({ ...everyRecord(), sets: setsRecord({ darks: 2, flat: 'none' }) })
    expect(findings('camera', none).slice(4)).toEqual(['2 master darks.'])
    expect(findings('mapping', records())).toEqual([
      'A pixel is 0.500 µm on the stage.',
      'The image is turned \u22121.3° against the stage.',
      'The fit is within 0.31 px.',
      'One move was left out: the image’s shift was unsure.',
    ])
    expect(findings('mapping', records({}))).toEqual([])
  })

  it('writes lengths as people read them', () => {
    expect(formatUm(-0.04)).toBe('0.0 µm')
    expect(formatUm(12.345)).toBe('12.3 µm')
    expect(formatUm(-1234.5)).toBe('\u22121235 µm')
  })
})
