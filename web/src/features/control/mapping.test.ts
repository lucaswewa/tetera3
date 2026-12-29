// The double-click's arithmetic (ADR-0041, 16), on the numbers of tetera-calibration's tests of
// `Mapping`: a record of a camera turned −30°, a pixel 0.24 µm, 1600 × 1200; a point brought to
// the middle by the matrix times the way there, binned, in a region, and not where the record is
// stale or isn't one to move by; and the record read as the service writes it.
import { describe, expect, it } from 'vitest'
import type { Point } from '../live-image'
import {
  MAPPING_VERSION,
  mappingOf,
  matrixFor,
  staleness,
  toMiddle,
  type CameraStageMapping,
  type Matrix,
  type Move,
  type Setup,
} from './mapping'

const WITHIN = 1e-9

const SIN = Math.sin(Math.PI / 6)
const COS = Math.cos(Math.PI / 6)
const IMAGE_TO_STAGE: Matrix = [
  [-0.24 * COS, -0.24 * SIN],
  [0.24 * SIN, -0.24 * COS],
]

const SETUP: Setup = {
  camera: 'Tetera virtual camera',
  serial: 'SIM-1',
  mode: 0,
  format: { kind: 'mono8' },
  binning: { x: 1, y: 1 },
  roi: null,
  width: 1600,
  height: 1200,
  objective: '10x',
}

const RECORD: CameraStageMapping = {
  setup: SETUP,
  made: '2026-12-28T21:24:05.5Z',
  image_to_stage: IMAGE_TO_STAGE,
  step_um: 0.3125,
}

/** Points across the frame, and beyond it, in the pixels of the frames measured. */
const POINTS: readonly [number, number][] = [
  [0, 0],
  [800, 600],
  [1599.5, 0.5],
  [123.25, 987.75],
  [-400, 1300],
  [2000, -50],
]

/** Pixel (`x`, `y`) of frames `width` × `height`, as the live image gives it. */
function shareOf(x: number, y: number, width: number, height: number): Point {
  return { x: x / width - 0.5, y: y / height - 0.5 }
}

function near(a: Move | undefined, b: Move): void {
  expect(a).toBeDefined()
  expect(Math.hypot(a!.x - b.x, a!.y - b.y)).toBeLessThan(WITHIN)
}

/** `matrix` times (`dx`, `dy`). */
function times([[a, b], [c, d]]: Matrix, dx: number, dy: number): Move {
  return { x: a * dx + b * dy, y: c * dx + d * dy }
}

/** How far the content moves, pixels, as the stage moves by `move`: the matrix's inverse. */
function onImage([[a, b], [c, d]]: Matrix, move: Move): Move {
  const det = a * d - b * c
  return { x: (d * move.x - b * move.y) / det, y: (a * move.y - c * move.x) / det }
}

describe('the double-click’s move', () => {
  it('brings a point to the middle: the matrix times the way there', () => {
    for (const [x, y] of POINTS) {
      const moved = toMiddle(RECORD, SETUP, shareOf(x, y, 1600, 1200))
      near(moved, times(IMAGE_TO_STAGE, 800 - x, 600 - y))
      const content = onImage(IMAGE_TO_STAGE, moved!)
      near({ x: x + content.x, y: y + content.y }, { x: 800, y: 600 })
    }
    near(toMiddle(RECORD, SETUP, { x: 0, y: 0 }), { x: 0, y: 0 })
  })

  it('is ADR-0041’s: the matrix times the shares from the middle, of the region in the mode’s pixels, over the binning measured', () => {
    const now: Setup = { ...SETUP, binning: { x: 2, y: 4 }, width: 800, height: 300 }
    const point = { x: 0.3, y: -0.45 }
    // (0.5 − fx)·w·bx/Bx is −x·w·bx/Bx, with x from the middle.
    near(toMiddle(RECORD, now, point), times(IMAGE_TO_STAGE, -0.3 * 1600, 0.45 * 1200))
  })

  it('binned, moves the same point of the field the same way', () => {
    const now: Setup = { ...SETUP, binning: { x: 2, y: 4 }, width: 800, height: 300 }
    for (const [x, y] of POINTS) {
      // The same point of the field, in each one's pixels.
      const then = toMiddle(RECORD, SETUP, shareOf(x, y, 1600, 1200))
      const binned = toMiddle(RECORD, now, shareOf(x / 2, y / 4, 800, 300))
      near(binned, then!)
    }
    const [[a, b], [c, d]] = IMAGE_TO_STAGE
    expect(matrixFor(RECORD, now)).toEqual([
      [a * 2, b * 4],
      [c * 2, d * 4],
    ])
  })

  it('in a region, brings a point to the region’s middle', () => {
    const regions = [
      { roi: { x: 0, y: 0, width: 800, height: 600 }, binning: 1, width: 800, height: 600 },
      { roi: { x: 400, y: 300, width: 800, height: 600 }, binning: 2, width: 400, height: 300 },
    ]
    for (const { roi, binning, width, height } of regions) {
      const now: Setup = { ...SETUP, roi, binning: { x: binning, y: binning }, width, height }
      near(toMiddle(RECORD, now, { x: 0, y: 0 }), { x: 0, y: 0 })
      for (const [x, y] of POINTS) {
        // A point of the region, and the region's middle, in the whole frame's pixels.
        const whole = { x: roi.x + x * binning, y: roi.y + y * binning }
        const middle = { x: roi.x + (width / 2) * binning, y: roi.y + (height / 2) * binning }
        near(
          toMiddle(RECORD, now, shareOf(x, y, width, height)),
          times(IMAGE_TO_STAGE, middle.x - whole.x, middle.y - whole.y),
        )
      }
    }
  })

  it('doesn’t hold for another camera, mode, format or objective, but follows binning and region', () => {
    const changes: [Partial<Setup>, string][] = [
      [{ camera: 'Allied Vision 1800 U-507m' }, 'camera'],
      [{ serial: null }, 'camera'],
      [{ mode: 1 }, 'mode'],
      [{ format: { kind: 'mono16', significant_bits: 12 } }, 'format'],
      [{ objective: '20x' }, 'objective'],
      [{ objective: null }, 'objective'],
    ]
    for (const [change, why] of changes) {
      const now = { ...SETUP, ...change }
      expect(staleness(SETUP, now)).toBe(why)
      expect(toMiddle(RECORD, now, { x: 0.1, y: 0.1 })).toBeUndefined()
    }
    const followed: Partial<Setup>[] = [
      { binning: { x: 2, y: 2 } },
      { roi: { x: 0, y: 0, width: 800, height: 600 } },
      { width: 800, height: 600 },
      // The same format, its details written in another order.
      { format: { significant_bits: 12, kind: 'mono16' } },
    ]
    const deeper = {
      ...RECORD,
      setup: { ...SETUP, format: { kind: 'mono16', significant_bits: 12 } },
    }
    for (const change of followed) {
      const record = 'format' in change ? deeper : RECORD
      const now = { ...SETUP, ...change }
      expect(staleness(record.setup, now)).toBeUndefined()
      expect(toMiddle(record, now, { x: 0.1, y: 0.1 })).toBeDefined()
    }
  })

  it('doesn’t move by a record that can’t be used', () => {
    const point = { x: 0.2, y: -0.1 }
    const flat = {
      ...RECORD,
      image_to_stage: [
        [0.24, 0.48],
        [0.5, 1.0],
      ] as const,
    }
    expect(toMiddle(flat, SETUP, point)).toBeUndefined()
    const broken = {
      ...RECORD,
      image_to_stage: [
        [NaN, 0],
        [0, -0.24],
      ] as const,
    }
    expect(toMiddle(broken, SETUP, point)).toBeUndefined()
    for (const step_um of [0, -1, Infinity, NaN]) {
      expect(toMiddle({ ...RECORD, step_um }, SETUP, point)).toBeUndefined()
    }
  })
})

describe('the mapping’s record', () => {
  /** The record as the service writes it: tetera-calibration's test of its JSON. */
  const WRITTEN = {
    setup: {
      camera: 'Tetera virtual camera',
      serial: 'SIM-1',
      mode: 0,
      format: { kind: 'mono8' },
      binning: { x: 1, y: 1 },
      roi: null,
      width: 1600,
      height: 1200,
      objective: '10x',
    },
    made: '2026-12-28T21:24:05.5Z',
    image_to_stage: IMAGE_TO_STAGE,
    step_um: 0.3125,
    geometry: { pixel_um: 0.24, rotation_deg: -30, mirrored: false, anisotropy: 0, skew_deg: 0 },
    residual: 0.004,
    axes: [
      { axis: 'x', move_um: 28.75, kept: 18, unsure: 0, play: 2, backlash_um: 4.9 },
      { axis: 'y', move_um: 28.75, kept: 19, unsure: 1, play: 0, backlash_um: null },
    ],
    moves: [
      {
        axis: 'x',
        run: 1,
        stage: { x: -28.75, y: 0.0 },
        shift: { x: 86.1, y: 49.7 },
        ratio: 30.1,
        left_out: 'play',
      },
    ],
  }

  it('is read as the service writes it', () => {
    expect(mappingOf({ version: MAPPING_VERSION, values: WRITTEN })).toEqual(RECORD)
  })

  it('is none where nothing is kept', () => {
    expect(mappingOf(null)).toBeUndefined()
    expect(mappingOf(undefined)).toBeUndefined()
  })

  it('can’t be read in another version, or as anything but a mapping’s', () => {
    expect(mappingOf({ version: 0, values: WRITTEN })).toBe('unreadable')
    expect(mappingOf({ version: 2, values: WRITTEN })).toBe('unreadable')
    const broken: Record<string, unknown>[] = [
      {},
      { ...WRITTEN, setup: undefined },
      { ...WRITTEN, setup: { ...WRITTEN.setup, width: 0 } },
      { ...WRITTEN, setup: { ...WRITTEN.setup, binning: { x: 0, y: 1 } } },
      { ...WRITTEN, setup: { ...WRITTEN.setup, format: 'mono8' } },
      { ...WRITTEN, image_to_stage: [[1, 0]] },
      {
        ...WRITTEN,
        image_to_stage: [
          [1, '0'],
          [0, 1],
        ],
      },
      { ...WRITTEN, step_um: '0.3125' },
      { ...WRITTEN, made: 0 },
    ]
    for (const values of broken) {
      expect(mappingOf({ version: MAPPING_VERSION, values })).toBe('unreadable')
    }
  })

  it('takes what a record leaves out as none', () => {
    const setup: Record<string, unknown> = { ...WRITTEN.setup }
    delete setup.roi
    delete setup.objective
    const read = mappingOf({ version: MAPPING_VERSION, values: { ...WRITTEN, setup } })
    expect(read).toEqual({ ...RECORD, setup: { ...SETUP, objective: null } })
  })
})
