// Checkpoint C's step 6 (P3.11): the Alvium 1800 U-507m, the camera that takes the MIChrome 20's
// place, with configs/allied-vision-alvium.toml's devices: the camera named by its Vimba X ID,
// as P2.26's tests take it, and the simulated stage, which moves nothing the camera sees. Its
// view empty and lit, its calibration from Settings › Camera sets its exposure and takes its flat,
// with no white balance, as the Alvium is monochrome; then its darks, with the camera covered by
// the person at it, which the test waits for, as the frames go dark, and uncovered after; and the
// live view is even. Only when TETERA_VIMBA_CAMERA names the camera, as P2.26's, P3.04's
// `camera_alvium.rs` and P3.06's `flat_alvium.rs` run: it streams a real camera, which only the
// owner's word allows. Written, and not run by P3.11, which had no such word (its notes say how
// the orchestrator runs it). Each wait is for what the page shows, or for what the service or the
// camera says, never for a time.
import { expect, test, type Service } from '../api/service.js'
import { ALVIUM } from '../checkpoint-b/cameras.js'
import { stageOf, withCamera } from '../checkpoint-b/camera.js'
import {
  A_RUN,
  EVEN,
  FIRST_LOAD,
  POINTER,
  USE,
  axe,
  button,
  goTo,
  inSection,
  labelled,
  nextFrame,
  noted,
  ranWell,
  record,
  said,
  type Judged,
} from './harness.js'
import { asked } from './steps.js'

test.use({ ...USE, serviceDevices: stageOf(ALVIUM.config) })

test.skip(ALVIUM.skip !== undefined, ALVIUM.skip ?? '')

/**
 * How long the person at the camera has to cover it, and to uncover it after: the bound of a
 * failure, as they are told what to do at each.
 */
const BY_HAND = { timeout: 600_000 }

/** How dark a covered camera's frames are, and how bright a lit one's: means, 0 to 255. */
const COVERED = 16
const LIT = 64

/** The camera's next frames judged until `ok` says one is as asked, within `bound`. */
async function until(
  page: Parameters<typeof nextFrame>[0],
  service: Service,
  ok: (frame: Judged) => boolean,
  bound: { timeout: number },
): Promise<Judged> {
  let last: Judged | undefined
  await expect
    .poll(async () => {
      last = await nextFrame(page, service)
      return ok(last) ? 'as asked' : said(last)
    }, bound)
    .toBe('as asked')
  return last as Judged
}

test('step 6, on the Alvium: its calibration sets its exposure and takes its flat, with no white balance; its darks, covered; and the live view even after', async ({
  page,
  service,
}) => {
  test.setTimeout(2_400_000)
  // Made as Checkpoint B's step 2 makes it: its settings first, then healthy.
  await withCamera(service, ALVIUM)
  await page.goto('/#/settings/camera')
  await expect(page.locator('.settings-tab .section #settings-section-title')).toHaveText(
    'Camera',
    FIRST_LOAD,
  )
  // The view empty and lit, as the person at the camera leaves it.
  await until(page, service, (frame) => frame.green > LIT, BY_HAND)

  const calibration = labelled(page, 'settings-camera-calibration')
  await asked(page, POINTER, calibration, 'Run the camera’s calibration')
  await ranWell(calibration, 'Run the camera’s calibration', 'The camera is calibrated')
  const camera = (await record(service, 'calibration.camera'))?.values as {
    steps: { workflow: string; outcome: string; reason?: string }[]
  }
  expect(camera.steps.map((step) => [step.workflow, step.outcome, step.reason ?? null])).toEqual([
    ['white_balance', 'skipped', 'monochrome'],
    ['flat', 'ran', null],
    ['background_detection', 'ran', null],
  ])
  await axe(page)

  // The darks, the camera covered: the person told, and the frames dark before they are taken.
  const dark = labelled(page, 'settings-camera-dark')
  await POINTER.press(page, button(dark, 'Take darks'))
  const darks = page.getByRole('dialog', { name: 'Take darks', exact: true })
  await expect(darks).toContainText('Cover the camera, or keep any light from it')
  console.log('Checkpoint C, step 6: cover the camera now.')
  await until(page, service, (frame) => frame.green < COVERED, BY_HAND)
  await POINTER.press(page, button(darks, 'Take darks'))
  await ranWell(dark, 'Take darks', 'The darks are taken')

  // Uncovered, the live view even: its flat applies, with its dark.
  console.log('Checkpoint C, step 6: uncover the camera now.')
  await until(page, service, (frame) => frame.green > LIT, BY_HAND)
  const even = await until(page, service, (frame) => frame.worst <= EVEN, A_RUN)
  noted('the Alvium’s live view, even', said(even))
  await goTo(page, POINTER, 'View')
  await expect(page.locator('main .live-image')).toHaveAttribute('data-status', 'live')
  await goTo(page, POINTER, 'Settings')
  await inSection(page, POINTER, 'Camera')
  await expect(labelled(page, 'settings-camera-flat')).toContainText('A master flat at')
})
