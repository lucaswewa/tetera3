// Checkpoint D's step 6 (P4.10): a snake scan on grblHAL's simulated stage, stitched and viewed in
// deep zoom, with configs/grblhal-simulated.toml's devices, the simulator started on a port the
// system picks and named in the device's settings, as Checkpoint C's step 5 starts it
// (checkpoint-c/grbl.spec.ts). The stage is first moved a millimetre into the simulator's travel,
// which runs from 0 towards minus on each axis (P2.07), z too: the simulated camera's focus is put
// there by its settings, as its z in focus is 0 by default, where an autofocus's search would pass
// the travel's end. The slide keeps the simulated camera's default specimen, its blobs, on which
// Checkpoint C's step 5 measured the mapping, and which the stitch's own tests scan: the mapping,
// tried on the tissue there, kept 4 of its 20 moves along x, too few to fit. Then, by pointer and
// by keyboard alone: the stage focused from Control; the camera–stage mapping measured there,
// straight, as Checkpoint C measured it from Settings, the scan finding its fields by it; a 2 × 2
// snake from the Slide Scan tab, a smart stack at each field, stitched by itself; each tile within
// a pixel of where the truth puts it, the simulator as built having no play; and the stitched
// image in the viewer, zoomed to its pixels. Only with TETERA_GRBL_SIM=1, as P2.07's tests on the
// simulator run, one at a time. Each wait is for what the page shows, or for what the service
// says, never for a time.
import { mkdir, writeFile } from 'node:fs/promises'
import { join } from 'node:path'
import { expect, test, type Service } from '../api/service.js'
import { asBuilt, simulatorSettings, type Simulator } from '../checkpoint-b/grbl.js'
import { devicesOf, fitted } from '../checkpoint-b/harness.js'
import {
  CHANGE,
  DEPTH_OF_FIELD,
  FIRST_LOAD,
  KEYBOARD,
  POINTER,
  USE,
  axe,
  button,
  goTo,
  read,
  type Hands,
} from '../checkpoint-c/harness.js'
import { movedTo } from '../checkpoint-c/steps.js'
import * as scan from '../features/slide-scan/tab.js'
import { focusZ, noted, offTruth, opened, ran, sizeOf, tilesOf, truths, zsOf } from './harness.js'
import { SCANNING, SITE, focused, viewer } from './steps.js'

/** The step's configuration, and its devices: the stage's kind, and the others. */
const CONFIG = 'grblhal-simulated.toml'
const { stage: KIND = '', ...OTHERS } = devicesOf(CONFIG)

test.use({ ...USE, serviceDevices: OTHERS })

test.skip(
  process.env.TETERA_GRBL_SIM !== '1',
  'grblHAL’s simulator is run only with TETERA_GRBL_SIM=1, as P2.07’s tests on it are',
)

/** A whole test's bound: the mapping's run, the scan's, and the rest. */
test.describe.configure({ timeout: 1_800_000 })

/** The simulator of the test running, stopped after it, before its folder goes. */
let sim: Simulator | undefined

test.afterEach(async () => {
  await sim?.stop()
  sim = undefined
})

/** grblHAL's simulator's step, µm: 250 a millimetre, as built (P2.19's notes). */
const STEP = 4

/**
 * The stage's z at which the simulated camera's focal plane lies at the slide, µm: a millimetre
 * into the simulator's z travel, which ends at 0.
 */
const FOCUS_Z = -1_000

/** Where the stage starts each test: a millimetre into the simulator's travel along each axis. */
const INTO = { x: -1_000, y: -1_000, z: FOCUS_Z }

/** The scan's name, so that its stitched image is found. */
const NAME = 'Checkpoint D on grblHAL'

/**
 * The service given the stage on the simulator as built, healthy, and the camera's focus within
 * the simulator's travel, in its settings as Settings would keep them.
 */
async function onTheSimulator(service: Service) {
  await service.stop()
  const settings = join(service.folder, 'settings')
  await mkdir(settings, { recursive: true })
  await writeFile(
    join(settings, 'device.sim-camera.json'),
    JSON.stringify({ version: 1, values: { focus_z_um: FOCUS_Z } }),
  )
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
}

for (const hands of [POINTER, KEYBOARD] as Hands[]) {
  test(`step 6 by ${hands.by === 'pointer' ? 'pointer' : 'keyboard alone'}: on grblHAL’s simulator, a snake stitched and viewed in deep zoom`, async ({
    page,
    service,
  }) => {
    await onTheSimulator(service)
    await opened(page, hands.by === 'pointer' ? 'light' : 'dark')
    await movedTo(page, service, hands, INTO, STEP)
    // How far from the truth's focus the autofocus stopped, said, not judged: on the simulator,
    // which places z only to its steps, it stopped 0.25 to 7.75 µm from it in this phase's
    // runs, the furthest beside a build. What the scan needs of it is a start near the focus: its
    // smart stack takes each field's sharpest plane, judged at the scan's end.
    await focused(page, service, hands, 'on grblHAL’s simulator', null)
    // The mapping the scan finds its fields by, measured where the stage is.
    await ran(service, 'camera_stage_mapping', 'run', { settings: {} })

    // A 2 × 2 snake, from the tab, stitched by itself.
    await goTo(page, hands, 'Slide Scan')
    await expect(scan.start(page)).toBeEnabled(FIRST_LOAD)
    await hands.choose(page, scan.workflow(page), 'Snake scan')
    await hands.type(page, scan.field(page, 'Columns'), '2')
    await hands.type(page, scan.field(page, 'Rows'), '2')
    await hands.press(page, button(scan.part(page, 'New scan'), 'More'))
    const name = scan.field(page, 'Name')
    if (hands.by === 'pointer') await name.fill(NAME)
    else {
      await name.focus()
      await page.keyboard.type(NAME)
    }
    await scan.free(service)
    await hands.press(page, scan.start(page))
    await expect(scan.part(page, 'Scanning')).toBeVisible(SITE)
    const ended = scan.part(page, 'Scan ended')
    await expect(ended).toBeVisible(SCANNING)
    await expect(scan.said(page)).toContainText(
      /Scanned 4 sites, taking 4 images in [^:]+: every site was visited; stitched\./,
    )
    const stitching = ended.locator('[data-stitching]')
    await expect(stitching).toHaveText(/^Stitched 4 tiles into \d+ × \d+ pixels/)
    noted('the snake on grblHAL’s simulator', await stitching.innerText())
    await axe(page)

    // Each field in focus: each image's z within half the depth of field of the truth's focus,
    // and half a step, as the simulator places z only to its steps. The blobs lie flat and the
    // focus doesn't drift in this configuration, so the truth's focus now is each field's.
    const focus = await focusZ(service)
    const offs = (await zsOf(service, await scan.datasetOf(page))).map((z) => z - focus)
    noted('each field from the focus', `${offs.map((um) => um.toFixed(2)).join(', ')} µm`)
    expect(offs).toHaveLength(4)
    for (const [field, um] of offs.entries()) {
      expect(Math.abs(um), `field ${field}`).toBeLessThanOrEqual(DEPTH_OF_FIELD / 2 + STEP / 2)
    }

    // Each tile within a pixel of where the truth puts it: the simulator has no play.
    const stitched = await scan.datasetOf(page, 'Open the stitched image')
    const off = offTruth(await tilesOf(service, stitched), (await truths(service)).image_to_stage)
    noted('each tile from its truth', `${off.map((px) => px.toFixed(2)).join(', ')} pixels`)
    for (const [tile, px] of off.entries()) expect(px, `tile ${tile}`).toBeLessThan(1)

    // In deep zoom: all of it, then its pixels, by + or the wheel.
    await hands.press(page, scan.link(ended, 'Open the stitched image'))
    const shown = viewer(page, `${NAME}, stitched`)
    await expect(shown).toBeVisible(FIRST_LOAD)
    const deep = page.getByRole('img', { name: `${NAME}, stitched, in deep zoom` })
    await expect(deep).toHaveAttribute('data-sharp', 'true', FIRST_LOAD)
    const size = await sizeOf(service, stitched)
    const scale = async () => Number(await deep.getAttribute('data-scale'))
    const fitted = await scale()
    expect(fitted).toBeLessThan(1)
    let presses = 0
    while (fitted * 1.5 ** presses < 1) presses += 1
    if (hands.by === 'pointer') {
      const box = await deep.boundingBox()
      if (box === null) throw new Error('the picture isn’t shown')
      await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2)
      for (let i = 0; i < presses; i += 1) {
        const before = await scale()
        await expect(async () => {
          await page.mouse.wheel(0, -100)
          await expect.poll(scale, { timeout: 2_000 }).toBeGreaterThan(before)
        }).toPass()
      }
    } else {
      for (let i = 0; i < presses; i += 1) await page.keyboard.press('+')
    }
    await expect.poll(scale, CHANGE).toBeGreaterThanOrEqual(1)
    await expect(deep).toHaveAttribute('data-sharp', 'true', FIRST_LOAD)
    noted(
      'in deep zoom',
      `${size.width} × ${size.height} pixels, zoomed to ${(await scale()).toFixed(2)}`,
    )
    await axe(page)
  })
}
