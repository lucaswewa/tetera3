// What Settings' calibrations work out (P3.12), over the records the server wrote on the
// simulator: each record read, or taken as missing with why; whether it is stale for the camera
// or the stage now; the current calibration set and the dark the live view subtracts; the stage's
// backlash to compensate; the mapping's moves, field of view and the moves it left out; and the
// words each is said in.
import { describe, expect, it } from 'vitest'
import {
  cameraNow,
  currentSet,
  darkFor,
  differences,
  exposureWords,
  isMonochrome,
  staleWords,
} from './camera'
import { lit } from './light'
import { fieldOfView, leftOut, moveByShare, stageMove } from './mapping'
import {
  BACKGROUND_RECORD,
  CAMERA_RECORD,
  MAPPING,
  SETS_RECORD,
  STAGE_RECORD,
  interpret,
  type CalibrationSets,
  type CameraStageMapping,
  type StageCalibration,
} from './records'
import { applied, compensation, foundWords, stageDifferences, stageNow } from './stage'
import { MONOCHROME, cameraCapabilities, cameraConfig, records, stageCapabilities } from './testing'
import { formatNumber, formatTime, why } from './words'

/** The record of `owner` the server wrote, read as `kind` reads it: throws if it doesn't read. */
function kept<T>(kind: Parameters<typeof interpret<T>>[0]): T {
  const read = interpret(kind, records()[kind.owner])
  if (read.state !== 'kept') throw new Error(`${kind.owner}: ${read.state}`)
  return read.record
}

const NOW = cameraNow(cameraCapabilities(), 0, null, cameraConfig())!

describe('the records', () => {
  it('read each the server wrote', () => {
    for (const kind of [MAPPING, STAGE_RECORD, CAMERA_RECORD, BACKGROUND_RECORD, SETS_RECORD]) {
      expect(interpret<unknown>(kind, records()[kind.owner]).state, kind.owner).toBe('kept')
    }
  })

  it('take one not kept, of another version, or that doesn’t read, as missing', () => {
    expect(interpret(CAMERA_RECORD, null)).toEqual({ state: 'none' })
    const record = records()['calibration.camera']!
    expect(interpret(CAMERA_RECORD, { ...record, version: 2 })).toEqual({
      state: 'other-version',
      version: 2,
    })
    const values = record.values as Record<string, unknown>
    expect(interpret(CAMERA_RECORD, { version: 1, values: { ...values, made: 3 } })).toEqual({
      state: 'unreadable',
    })
    expect(interpret(CAMERA_RECORD, 'kept')).toEqual({ state: 'unreadable' })
  })
})

describe('the camera now', () => {
  it('is the record’s setup on the simulator, which is in colour', () => {
    const camera = kept(CAMERA_RECORD)
    expect(differences(camera.setup, NOW)).toEqual([])
    expect(isMonochrome(NOW)).toBe(false)
    expect(isMonochrome(cameraNow(cameraCapabilities(MONOCHROME), 0, null, cameraConfig())!)).toBe(
      true,
    )
  })

  it('says how a record’s setup differs: the mode, the objective, the camera', () => {
    const { setup } = kept(CAMERA_RECORD)
    expect(staleWords(setup, cameraNow(cameraCapabilities(), 1, null, cameraConfig())!)).toBe(
      'It was measured with its mode full.',
    )
    expect(
      staleWords(setup, cameraNow(cameraCapabilities(), 0, { name: '20×' }, cameraConfig())!),
    ).toBe('It was measured with no objective.')
    const other = { ...cameraCapabilities(), model: 'Alvium 1800 U-507m' }
    expect(staleWords(setup, cameraNow(other, 0, null, cameraConfig())!)).toBe(
      'It was measured with another camera, the Tetera simulated camera.',
    )
  })

  it('says a record of another format, binning or region stale, but the mapping for its format', () => {
    const { setup } = kept(CAMERA_RECORD)
    const now = (changes: Record<string, unknown>) =>
      cameraNow(cameraCapabilities(), 0, null, cameraConfig(changes))!
    expect(staleWords(setup, now({ format: { kind: 'bayer8', pattern: 'RGGB' } }))).toBe(
      'It was measured with its format bayer16 RGGB of 12 bits.',
    )
    const binned = now({ binning: { x: 2, y: 2 }, roi: { x: 0, y: 0, width: 800, height: 600 } })
    expect(staleWords(setup, binned)).toBe(
      'It was measured with no binning and the whole mode read.',
    )
    const { setup: mapped } = kept(MAPPING)
    expect(staleWords(mapped, binned, 'binning and region')).toBeUndefined()
    expect(staleWords(mapped, now({ format: { kind: 'bayer8' } }), 'binning and region')).toBe(
      'It was measured with its format bayer16 RGGB of 12 bits.',
    )
  })

  it('tells only what it can where the camera serves no config', () => {
    const { setup } = kept(CAMERA_RECORD)
    const told = cameraNow(cameraCapabilities(), 0, null, null)!
    expect(told.layout).toBeUndefined()
    expect(staleWords({ ...setup, binning: { x: 2, y: 2 } }, told)).toBeUndefined()
  })

  it('isn’t known until the objective and the config are: none is said with null', () => {
    expect(cameraNow(cameraCapabilities(), 0, undefined, cameraConfig())).toBeUndefined()
    expect(cameraNow(cameraCapabilities(), undefined, null, cameraConfig())).toBeUndefined()
    expect(cameraNow(cameraCapabilities(), 0, null, undefined)).toBeUndefined()
  })
})

describe('the calibration set', () => {
  it('is the newest set fitting the camera now, at its newest version', () => {
    const sets = kept(SETS_RECORD)
    const current = currentSet(sets, NOW)!
    expect([current.set.id, current.version.version]).toEqual([1, 4])
    expect(
      currentSet(sets, cameraNow(cameraCapabilities(), 2, null, cameraConfig())!),
    ).toBeUndefined()
  })

  it('has its dark within 2 % of the exposure, at the gain', () => {
    const version = currentSet(kept(SETS_RECORD), NOW)!.version
    expect(darkFor(version, 15.57, 1)?.exposure_ms).toBe(15.57)
    expect(darkFor(version, 15.57 * 1.019, 1)?.exposure_ms).toBe(15.57)
    expect(darkFor(version, 15.57 * 1.03, 1)).toBeUndefined()
    expect(darkFor(version, 15.57, 2)).toBeUndefined()
  })

  it('reads a version with no white balance or colour matrix in it', () => {
    const sets = kept(SETS_RECORD) as CalibrationSets
    const first = sets.sets[0]!.versions[0]!
    expect(first.colour_matrix).toBeUndefined()
    expect(first.white_balance?.gains).toHaveLength(3)
  })
})

describe('the stage', () => {
  const stage = (): StageCalibration => kept(STAGE_RECORD)

  it('is the record’s on the simulator, and another if an axis travels otherwise', () => {
    const now = stageNow(stageCapabilities())!
    expect(stageDifferences(stage().stage, now)).toEqual([])
    expect(stageDifferences(stage().stage, stageNow(stageCapabilities(40_000))!)).toEqual([
      'x travelling 100,000.0 µm',
    ])
  })

  it('says how each end was found: an end found by travel or bound is a limit', () => {
    const { range } = stage()
    expect(foundWords(range!.x.min.found)).toBe('found by the image')
    expect(foundWords(range!.y.min.found)).toBe(
      'at the search’s bound: a limit, not the stage’s end',
    )
    expect(foundWords('travel')).toBe('at the stage’s travel: a limit, not the stage’s end')
  })

  it('compensates x and y as measured, and keeps z’s', () => {
    const backlash = stage().backlash!
    const now = { x: 0, y: 0, z: 7 }
    expect(compensation(backlash, now)).toEqual({ x: 13, y: 6, z: 7 })
    expect(applied(backlash, now)).toBe(false)
    expect(applied(backlash, { x: 13, y: 6, z: 7 })).toBe(true)
  })
})

describe('the mapping', () => {
  const mapping = (): CameraStageMapping => kept(MAPPING)

  it('turns a move of the image into the stage’s', () => {
    const across = stageMove(mapping(), { x: 100, y: 0 })
    expect(across.x).toBeCloseTo(-24.0, 1)
    expect(Math.abs(across.y)).toBeLessThan(0.1)
    const quarter = moveByShare(mapping(), { x: 0.25, y: 0 })
    expect(quarter.x).toBeCloseTo(-96.0, 1)
  })

  it('has a field of view of the frame’s size on the stage, in µm and steps', () => {
    const field = fieldOfView(mapping())
    expect(field.widthUm).toBeCloseTo(384.0, 0)
    expect(field.heightUm).toBeCloseTo(290.7, 0)
    expect([field.widthSteps, field.heightSteps]).toEqual([1229, 930])
  })

  it('says the moves it left out, by run, as the workflow numbers them', () => {
    expect(leftOut(mapping())).toEqual([
      'Run 2 along x: its first move, as it took up the stage’s play',
      'Run 3 along x: its first move, as it took up the stage’s play',
      'Run 4 along x: its first move, as it took up the stage’s play',
    ])
    const unsure = mapping().moves.map((move, n) =>
      n < 2 ? { ...move, run: 0, left_out: 'unsure' as const } : move,
    )
    expect(leftOut({ ...mapping(), moves: unsure })[0]).toBe(
      'Run 1 along x: 2 moves, as their registrations weren’t sure',
    )
  })
})

describe('the words', () => {
  it('group thousands, write a minus, and round a nought to 0', () => {
    expect(formatNumber(1596)).toBe('1,596.0')
    expect(formatNumber(-898)).toBe('−898.0')
    expect(formatNumber(-0.04)).toBe('0.0')
    expect(formatNumber(Number.NaN)).toBe('—')
    expect(exposureWords(15.57, 1)).toBe('15.57 ms, gain 1')
    expect(exposureWords(10, null)).toBe('10 ms')
  })

  it('say why without its reason’s word', () => {
    expect(why('invalid_argument: the light is on')).toBe('The light is on')
    expect(why('the light is on')).toBe('The light is on')
  })

  it('say a time in the reader’s zone', () => {
    const at = formatTime('2026-12-29T21:07:35Z', { locale: 'en-GB', timeZone: 'UTC' })
    expect(at).toBe('29 Dec 2026, 21:07:35')
  })

  it('tell the light on, off, or unknown', () => {
    expect(lit([{ channel: 'transmitted', on: true }])).toBe(true)
    expect(lit([{ channel: 'transmitted', on: false }])).toBe(false)
    expect(lit(undefined)).toBeUndefined()
  })
})
