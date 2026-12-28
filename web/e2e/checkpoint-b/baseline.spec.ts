// Checkpoint B's baseline (P2.19), on the laptop: each camera's frame rate and the preview's
// latency on it, measured and recorded, never asserted (measure.ts). It runs only with
// TETERA_BASELINE=1, never in the gates, and alone, as the script runs it, against the server
// serving the built app itself: `npm run build` first. Each camera only with its own variable, as
// its step's tests (cameras.ts): Basler's emulated camera, Vimba X's simulated camera and the
// Alvium; and the device library's camera, P2.25's fixture across the extensions' ABI, which
// needs none. The release build is measured by naming it, TETERA_SERVER=target\release\
// tetera-server.exe, as P1.30's notes measured it; the library's camera is then the release
// build's too. What each measured goes to the test's output, and to the folder
// TETERA_BASELINE_OUT names, if it names one.
import { join } from 'node:path'
import { forCamera, withCamera, type Camera } from './camera.js'
import { ALVIUM, BASLER, VIMBA_SIMULATED } from './cameras.js'
import {
  FIRST_LOAD,
  USE,
  devicesOf,
  expect,
  heard,
  live,
  read,
  servingTheApp,
  test,
} from './harness.js'
import { DEVICES, installed, packed } from './kit.js'
import { measure, recorded, serverMeasured } from './measure.js'

/** How long a camera's baseline may take: a bound, past its slowest frames, never a wait. */
const BASELINE = 900_000

/** The frames each camera is measured over, after those it warms up on. */
const FRAMES = { warm: 15, count: 300 }

/** Whether the baseline is skipped: unless TETERA_BASELINE=1. */
const SKIPPED = process.env.TETERA_BASELINE !== '1'
const NOT_MEASURING = 'the baseline runs only with TETERA_BASELINE=1'

for (const camera of [BASLER, VIMBA_SIMULATED, ALVIUM] satisfies Camera[]) {
  test.describe(`the baseline on ${camera.name}`, () => {
    test.skip(SKIPPED, NOT_MEASURING)
    forCamera(camera)

    test(`the preview’s frame rate and latency on ${camera.name}`, async ({
      page,
      service,
    }, info) => {
      test.setTimeout(BASELINE)
      await withCamera(service, camera)
      await servingTheApp(service)
      const frames = heard(page)
      await page.goto(`${service.url}/#/view`)
      await live(page, 5, FIRST_LOAD)
      await recorded(info, camera.slug, [await measure(page, service, frames, camera.name, FRAMES)])
    })
  })
}

test.describe('the baseline on the device library’s camera', () => {
  test.skip(SKIPPED, NOT_MEASURING)
  test.use({ ...USE, serviceDevices: devicesOf('checkpoint-b.toml') })

  test('the preview’s frame rate and latency on the device library’s camera', async ({
    page,
    service,
  }, info) => {
    test.setTimeout(BASELINE)
    // Its package made with the kit, of the server's build, and installed, for the start that
    // serves the built app.
    const made = await packed(DEVICES, join(service.folder, 'made'), serverMeasured().profile)
    await installed(service, made)
    await servingTheApp(service)
    await expect
      .poll(async () => {
        const said = (await read(service, 'status', 'status')) as {
          devices: { role: string; level: string }[]
        }
        return said.devices.find((one) => one.role === 'camera')?.level
      }, FIRST_LOAD)
      .toBe('healthy')
    const frames = heard(page)
    await page.goto(`${service.url}/#/view`)
    await live(page, 5, FIRST_LOAD)
    await recorded(info, 'library', [
      await measure(page, service, frames, 'The device library’s camera', FRAMES),
    ])
  })
})
