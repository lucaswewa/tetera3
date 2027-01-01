// Checkpoint C's step 5 (P3.11): the simulated camera imaging through grblHAL's simulated stage,
// with configs/grblhal-simulated.toml's devices, the simulator started on a port the system
// picks and named in the device's settings, as Checkpoint B's step 3 starts it (P2.19's grbl.ts).
// The camera–stage mapping is measured from Settings, and the backlash, and a double-click brings
// a point to the middle by it, within 2 % of the image's width, as the simulator's truth judges
// where it lands: by pointer, and by keyboard alone, which brings it there by Move to, as a
// double-click has no key. The simulator as built starts at 0, 0, 0, its travel from there
// towards minus (P2.07), so the stage is first moved a millimetre into it, where the mapping's
// moves have room either way. Only with TETERA_GRBL_SIM=1, as P2.07's tests on the simulator run,
// one at a time. Each wait is for what the page shows, or for what the service says, never for a
// time.
import { join } from 'node:path'
import { expect, test, type Service } from '../api/service.js'
import { asBuilt, simulatorSettings, type Simulator } from '../checkpoint-b/grbl.js'
import { devicesOf, fitted } from '../checkpoint-b/harness.js'
import {
  CHANGE,
  FIRST_LOAD,
  KEYBOARD,
  MOVING,
  POINTER,
  USE,
  axe,
  button,
  goTo,
  inSection,
  labelled,
  noted,
  position,
  ranWell,
  read,
  record,
  section,
  still,
  truths,
  type Hands,
} from './harness.js'
import { AT, MISS, asked, doubleClick, liveImage, measured, movedTo } from './steps.js'

/** The step's configuration, and its devices: the stage's kind, and the others. */
const CONFIG = 'grblhal-simulated.toml'
const { stage: KIND = '', ...OTHERS } = devicesOf(CONFIG)

test.use({ ...USE, serviceDevices: OTHERS })

test.skip(
  process.env.TETERA_GRBL_SIM !== '1',
  'grblHAL’s simulator is run only with TETERA_GRBL_SIM=1, as P2.07’s tests on it are',
)

/** A whole test's bound: the mapping's run and the backlash's, and the rest. */
test.describe.configure({ timeout: 1_800_000 })

/** The simulator of the test running, stopped after it, before its folder goes. */
let sim: Simulator | undefined

test.afterEach(async () => {
  await sim?.stop()
  sim = undefined
})

/** grblHAL's simulator's step, µm: 250 a millimetre, as built (P2.19's notes). */
const STEP = 4

/** Where the stage starts each test: a millimetre into the simulator's travel along x and y. */
const INTO = { x: -1_000, y: -1_000 }

/** The service given the stage on the simulator as built, healthy, and the app on Control. */
async function onTheSimulator(page: Parameters<typeof goTo>[0], service: Service) {
  sim = await asBuilt(join(service.folder, 'simulator'))
  await fitted(service, 'stage', KIND, simulatorSettings(sim))
  await expect
    .poll(async () => {
      const said = (await read(service, 'status', 'status')) as {
        devices: { role: string; kind: string; level: string }[]
      }
      return said.devices.find((one) => one.role === 'stage')
    }, FIRST_LOAD)
    .toMatchObject({ kind: KIND, level: 'healthy' })
  await page.goto('/#/control')
  await expect(liveImage(page)).toHaveAttribute('data-status', 'live', FIRST_LOAD)
}

for (const hands of [POINTER, KEYBOARD] as Hands[]) {
  test(`step 5 by ${hands.by === 'pointer' ? 'pointer' : 'keyboard alone'}: on grblHAL’s simulator, the mapping and the backlash measured, and a point brought to the middle by them`, async ({
    page,
    service,
  }) => {
    await onTheSimulator(page, service)
    await movedTo(page, service, hands, INTO, STEP)

    // The mapping, from its section in Settings.
    await goTo(page, hands, 'Settings')
    await inSection(page, hands, 'Camera–stage mapping')
    await hands.press(page, button(section(page), 'Calibrate'))
    const calibrate = page.getByRole('dialog', { name: 'Calibrate', exact: true })
    await expect(calibrate).toBeVisible()
    await hands.press(page, button(calibrate, 'Calibrate'))
    await ranWell(section(page), 'Calibrate', 'The camera–stage mapping is calibrated')
    const truth = await truths(service)
    const mapped = (await record(service, 'calibration.camera_stage_mapping'))?.values
    const pixel = (mapped?.geometry as { pixel_um: number } | undefined)?.pixel_um ?? 0
    noted(
      'the mapping on grblHAL’s simulator',
      `a pixel of ${pixel.toFixed(4)} µm, the truth’s ${truth.camera.pixel.toFixed(4)}`,
    )
    expect(Math.abs(pixel / truth.camera.pixel - 1), `a pixel ${pixel} µm`).toBeLessThan(0.02)
    await axe(page)

    // The backlash, from Settings › Stage, at its settings' defaults: grblHAL's simulator has no
    // play. Its first probe move, 2 µm, is half the simulator's step, and the probe moves a step
    // at least, where at half a step the stage read as not moving, either way (P4.12).
    await inSection(page, hands, 'Stage')
    const backlash = labelled(page, 'settings-stage-backlash')
    await asked(page, hands, backlash, 'Measure the backlash')
    await ranWell(backlash, 'Measure the backlash', 'The backlash is measured')
    // What it lost is said without a sign where it rounds to nothing (P4.12).
    await expect(backlash).toContainText('Turning back, x loses ')
    await expect(backlash).not.toContainText('-0.0 µm')
    const kept = (await record(service, 'calibration.stage'))?.values.backlash as
      Record<'x' | 'y', { um: number }> | undefined
    // Without a sign where it rounds to nothing, as the summary says it (P4.12).
    const lost = (um: number | undefined) =>
      um === undefined ? um : (Math.round(um * 100) / 100 || 0).toFixed(2)
    noted(
      'the backlash on grblHAL’s simulator',
      `x ${lost(kept?.x.um)} µm, y ${lost(kept?.y.um)} µm`,
    )
    for (const axis of ['x', 'y'] as const) {
      expect(Math.abs(kept?.[axis].um ?? Number.NaN), `${axis} loses`).toBeLessThan(1)
    }
    await axe(page)

    // A point brought to the middle, by the mapping the service measured.
    await goTo(page, hands, 'Control')
    await expect(liveImage(page)).toHaveAttribute('data-status', 'live', CHANGE)
    const { matrix, width, height } = await measured(service)
    const point = { x: AT.x * width, y: AT.y * height }
    const before = await position(service)
    if (hands.by === 'pointer') {
      await doubleClick(page, AT)
      await expect
        .poll(async () => {
          const now = await position(service)
          return now.x !== before.x || now.y !== before.y
        }, MOVING)
        .toBe(true)
      await still(service)
    } else {
      const [[a, b], [c, d]] = matrix
      await movedTo(
        page,
        service,
        hands,
        {
          x: before.x - (a * point.x + b * point.y),
          y: before.y - (c * point.x + d * point.y),
        },
        STEP,
      )
    }
    // The stage's count is where the camera looks, as grblHAL's simulator has no play.
    const after = await position(service)
    const [[a, b], [c, d]] = truth.image_to_stage
    const [dx, dy] = [after.x - before.x, after.y - before.y]
    const det = a * d - b * c
    const now = {
      x: point.x + (d * dx - b * dy) / det,
      y: point.y + (a * dy - c * dx) / det,
    }
    const miss = Math.hypot(now.x, now.y)
    noted(
      'the point brought to the middle',
      `${miss.toFixed(1)} pixels from it, of ${(MISS * width).toFixed(0)}`,
    )
    expect(miss, `the point ${miss.toFixed(1)} px from the middle`).toBeLessThan(MISS * width)
  })
}
