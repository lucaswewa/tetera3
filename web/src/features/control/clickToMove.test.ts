// Double-click to move, on the Control tab: the point double-clicked on the live image brought to
// the middle by the camera–stage mapping kept, through the stage's `move_relative`, following the
// binning and region the camera is configured with, read at each double-click; without a mapping,
// or with one that is stale, of another version, or of no use, the stage not moved, why said, and
// the wizard's mapping offered; a camera whose configuration can't be read, a failed move and the
// busy instrument said; and a double-click let be while a move runs.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { nextTick } from 'vue'
import { LONGEST_POLL } from '../../api'
import { until } from '../../ui/testing'
import Control from '../../views/Control.vue'
import { closeWizard, useAsked } from '../calibration-wizard'
import { Decoder, Observers } from '../live-image/testing'
import { MAPPING_OWNER, type Matrix, type Setup } from './mapping'
import { CAMERA_CONFIG, ControlService, button, mountControl } from './testing'
import type { ControlParts, MountedControl } from './testing'

const mounted: MountedControl[] = []

beforeEach(() => {
  vi.useFakeTimers({
    toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval', 'performance', 'Date'],
  })
  localStorage.clear()
  new Decoder()
  new Observers()
})
afterEach(() => {
  for (const m of mounted.splice(0)) m.unmount()
  closeWizard()
  vi.useRealTimers()
  vi.unstubAllGlobals()
  localStorage.clear()
  document.body.innerHTML = ''
})

/** A camera turned −30°, a pixel 0.24 µm: tetera-calibration's tests' record. */
const IMAGE_TO_STAGE: Matrix = [
  [-0.24 * Math.cos(Math.PI / 6), -0.24 * Math.sin(Math.PI / 6)],
  [0.24 * Math.sin(Math.PI / 6), -0.24 * Math.cos(Math.PI / 6)],
]

/** The fake camera, mode 0, as a mapping measured with it records it. */
const SETUP: Setup = {
  camera: 'Tetera simulated camera',
  serial: null,
  mode: 0,
  format: { kind: 'bayer16', pattern: 'RGGB', significant_bits: 12 },
  binning: { x: 1, y: 1 },
  roi: null,
  width: 1600,
  height: 1200,
  objective: null,
}

/** The mapping's record, as the service writes it, measured with `setup`. */
function record(setup: Partial<Setup> = {}, more: Record<string, unknown> = {}) {
  return {
    setup: { ...SETUP, ...setup },
    made: '2026-12-29T09:00:00Z',
    image_to_stage: IMAGE_TO_STAGE,
    step_um: 0.3125,
    geometry: { pixel_um: 0.24, rotation_deg: -30, mirrored: false, anisotropy: 0, skew_deg: 0 },
    residual: 0.004,
    axes: [],
    moves: [],
    ...more,
  }
}

/** The service, its preview streaming, with `kept` as the mapping, if any. */
function serviceWith(kept?: unknown, parts: ControlParts = {}, version = 1): ControlService {
  const service = new ControlService({ preview: true, ...parts })
  if (kept !== undefined) service.kept.set(MAPPING_OWNER, { version, values: kept })
  return service
}

/** The tab, its live image showing a 640 × 480 frame, drawn 1000 × 750 in a box at (10, 20). */
async function framed(service: ControlService): Promise<MountedControl> {
  const m = mountControl(service, Control)
  mounted.push(m)
  const canvas = m.find<HTMLCanvasElement>('.live-image canvas')
  vi.spyOn(canvas, 'getBoundingClientRect').mockReturnValue({
    left: 10,
    top: 20,
    width: 1000,
    height: 1000,
  } as DOMRect)
  await until(() => expect(service.watched()).toBe(true))
  service.frame()
  await until(() => expect(canvas.dataset.frames).toBe('1'))
  return m
}

/** A double-click at (`x`, `y`) in the page: at (760, 520), a quarter of the frame right. */
function doubleClick(m: MountedControl, x = 760, y = 520): void {
  const canvas = m.find('.live-image canvas')
  canvas.dispatchEvent(new MouseEvent('dblclick', { clientX: x, clientY: y, bubbles: true }))
}

/** The matrix times (`dx`, `dy`). */
function times([[a, b], [c, d]]: Matrix, dx: number, dy: number) {
  return { x: a * dx + b * dy, y: c * dx + d * dy }
}

/** The stage's `n`th move by double-click, once it is asked for. */
const moveRun = (service: ControlService, n = 0) =>
  until(() => {
    const run = service.runsOf('stage', 'move_relative')[n]
    expect(run).toBeDefined()
    return run!
  })

/** What the tab says over the image, once it says it. */
const said = (m: MountedControl) => until(() => m.find('.image .notice'))

/** The service's runs followed to their ends: their last poll read. */
const polled = () => vi.advanceTimersByTimeAsync(LONGEST_POLL)

describe('a double-click on the live image', () => {
  it('brings the point to the middle by the mapping kept, through the stage’s move_relative', async () => {
    const service = serviceWith(record())
    const m = await framed(service)
    doubleClick(m)
    const moved = await moveRun(service)
    // A quarter of the frame right of the middle: 400 of its 1600 pixels.
    const want = times(IMAGE_TO_STAGE, -400, 0)
    const input = moved.input as { x: number; y: number; z: number }
    expect(input.x).toBeCloseTo(want.x, 9)
    expect(input.y).toBeCloseTo(want.y, 9)
    expect(input.z).toBe(0)
    expect(service.server.requests('POST /api/v1/settings/read').map((r) => r.body)).toEqual([
      JSON.stringify({ owner: MAPPING_OWNER }),
    ])
    moved.end('completed', { x: 0, y: 0, z: 0 })
    await polled()
    expect(m.all('.image .notice')).toEqual([])
  })

  it('follows the binning and the region the camera is configured with, as its config says', async () => {
    const service = serviceWith(record())
    const m = await framed(service)
    const region = { x: 400, y: 300, width: 800, height: 600 }
    service.tell('camera', 'config', { ...CAMERA_CONFIG, binning: { x: 2, y: 2 }, roi: region })
    // A quarter of the image right, and a quarter up: 187.5 px above the middle of 750.
    doubleClick(m, 760, 332.5)
    const moved = await moveRun(service)
    // A quarter of the region's 800 pixels right, and a quarter of its 600 up: in the frames now,
    // 400 × 300, binned 2 × 2, 100 and 75 of their pixels, each two of those measured.
    const want = times(IMAGE_TO_STAGE, -200, 150)
    const input = moved.input as { x: number; y: number }
    expect(input.x).toBeCloseTo(want.x, 9)
    expect(input.y).toBeCloseTo(want.y, 9)
  })

  it('doesn’t move without a mapping: it says why, and offers to measure one', async () => {
    const service = serviceWith()
    const m = await framed(service)
    doubleClick(m)
    const notice = await said(m)
    expect(notice.textContent).toContain('The camera–stage mapping isn’t measured')
    expect(notice.textContent).toContain('Double-clicking the image moves the stage by it')
    expect(notice.getAttribute('role')).toBe('alert')
    expect(service.runsOf('stage', 'move_relative')).toEqual([])
    expect(useAsked().value).toBeUndefined()
    button('Measure the mapping', notice).click()
    await nextTick()
    expect(useAsked().value?.tasks).toEqual(['mapping'])
    expect(m.all('.image .notice')).toEqual([])
  })

  it('doesn’t move by a stale mapping: another camera, mode, format or objective, each said', async () => {
    const cases: [Partial<Setup>, ControlParts, string][] = [
      [{ camera: 'Allied Vision 1800 U-507m' }, {}, 'It was measured with another camera.'],
      [{ mode: 1 }, {}, 'It was measured in another of the camera’s modes.'],
      [{ objective: '10x' }, { objective: '20x' }, 'It was measured through another objective.'],
    ]
    for (const [setup, parts, why] of cases) {
      const service = serviceWith(record(setup), parts)
      const m = await framed(service)
      doubleClick(m)
      const notice = await said(m)
      expect(notice.textContent).toContain('The camera–stage mapping is stale')
      expect(notice.textContent).toContain(why)
      expect(() => button('Measure the mapping', notice)).not.toThrow()
      expect(service.runsOf('stage', 'move_relative')).toEqual([])
      m.unmount()
      mounted.splice(mounted.indexOf(m), 1)
    }
    // Another format, as the camera is configured.
    const service = serviceWith(record())
    const m = await framed(service)
    service.tell('camera', 'config', {
      ...CAMERA_CONFIG,
      format: { kind: 'bayer8', pattern: 'RGGB' },
    })
    doubleClick(m)
    expect((await said(m)).textContent).toContain('It was measured in another pixel format.')
    expect(service.runsOf('stage', 'move_relative')).toEqual([])
  })

  it('reads how the camera is configured at each double-click', async () => {
    const service = serviceWith(record())
    const m = await framed(service)
    doubleClick(m)
    const first = await moveRun(service)
    first.end('completed', { x: 0, y: 0, z: 0 })
    await polled()
    // The same point of the image, the camera now reading out its middle quarter alone: half as
    // far from the middle in the pixels measured.
    const region = { x: 400, y: 300, width: 800, height: 600 }
    service.tell('camera', 'config', { ...CAMERA_CONFIG, roi: region })
    doubleClick(m)
    const second = await moveRun(service, 1)
    const [one, two] = [first, second].map((run) => run.input as { x: number; y: number })
    const [want1, want2] = [times(IMAGE_TO_STAGE, -400, 0), times(IMAGE_TO_STAGE, -200, 0)]
    expect([one!.x, one!.y, two!.x, two!.y].map((v) => v.toFixed(9))).toEqual(
      [want1.x, want1.y, want2.x, want2.y].map((v) => v.toFixed(9)),
    )
  })

  it('doesn’t move where how the camera is configured can’t be read, and says so', async () => {
    const configs = [{ mode: 0 }, { ...CAMERA_CONFIG, mode: 5 }, null]
    for (const config of configs) {
      const service = serviceWith(record())
      service.tell('camera', 'config', config)
      const m = await framed(service)
      doubleClick(m)
      const notice = await said(m)
      expect(notice.textContent).toContain('The stage didn’t move')
      expect(notice.textContent).toContain('How the camera is configured can’t be read')
      expect(() => button('Measure the mapping', notice), JSON.stringify(config)).toThrow()
      expect(service.runsOf('stage', 'move_relative')).toEqual([])
      m.unmount()
      mounted.splice(mounted.indexOf(m), 1)
    }
  })

  it('doesn’t move by the objective the record names where the turret has none in place', async () => {
    const service = serviceWith(record({ objective: '10x' }), { objective: null })
    const m = await framed(service)
    doubleClick(m)
    expect((await said(m)).textContent).toContain('It was measured through another objective.')
  })

  it('doesn’t move by a record it can’t read or use, and offers to measure it again', async () => {
    const cases: [ControlService, string][] = [
      [serviceWith(record(), {}, 2), 'The camera–stage mapping can’t be read'],
      [serviceWith({ setup: SETUP }), 'The camera–stage mapping can’t be read'],
      [
        serviceWith(
          record(
            {},
            {
              image_to_stage: [
                [0.24, 0.48],
                [0.5, 1.0],
              ],
            },
          ),
        ),
        'The camera–stage mapping can’t move the stage',
      ],
      [serviceWith(record({}, { step_um: 0 })), 'The camera–stage mapping can’t move the stage'],
    ]
    for (const [service, title] of cases) {
      const m = await framed(service)
      doubleClick(m)
      const notice = await said(m)
      expect(notice.textContent).toContain(title)
      expect(() => button('Measure the mapping', notice)).not.toThrow()
      expect(service.runsOf('stage', 'move_relative')).toEqual([])
      m.unmount()
      mounted.splice(mounted.indexOf(m), 1)
    }
  })

  it('says why a move failed, and when the microscope is busy, offering no mapping', async () => {
    const service = serviceWith(record())
    const m = await framed(service)
    doubleClick(m)
    ;(await moveRun(service)).end('error', null, 'busy: the instrument is held by “Z-stack”')
    await polled()
    let notice = await said(m)
    expect(notice.textContent).toContain('The microscope is busy')
    expect(notice.textContent).toContain('held by “Z-stack”')
    expect(() => button('Measure the mapping', notice)).toThrow()
    button('Dismiss: The microscope is busy', notice).click()
    await nextTick()
    expect(m.all('.image .notice')).toEqual([])

    doubleClick(m)
    ;(await moveRun(service, 1)).end('error', null, 'hardware: the stage is in alarm')
    await polled()
    notice = await said(m)
    expect(notice.textContent).toContain('The stage didn’t move')
    expect(notice.textContent).toContain('the stage is in alarm')
  })

  it('lets a double-click be while a move runs, and takes the next once it has ended', async () => {
    const service = serviceWith(record())
    const m = await framed(service)
    doubleClick(m)
    const first = await moveRun(service)
    doubleClick(m, 300, 300)
    await vi.advanceTimersByTimeAsync(0)
    expect(service.runsOf('stage', 'move_relative')).toHaveLength(1)
    first.end('completed', { x: 0, y: 0, z: 0 })
    await polled()
    doubleClick(m)
    await until(() => expect(service.runsOf('stage', 'move_relative')).toHaveLength(2))
  })
})
