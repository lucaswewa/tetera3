// Settings › Camera–stage mapping (P3.12), against the service: tetera-server with the simulated
// stage, camera and light (e2e/api/service.ts), through the dev server. Calibrated from Settings
// on the simulator's blobs, and what it found shown, the record the server wrote reading as the
// one these tests seed; checked by a move the image follows, read back from the stage; from the
// keyboard; and its look, seeded, in both themes, with axe finding nothing, its dialog's too.
import type { Page } from '@playwright/test'
import { expect, test } from '../../api/service.js'
import {
  NO_LIVE_IMAGE,
  RUN_LIMIT,
  axe,
  button,
  kept,
  open,
  read,
  seedRecords,
  shape,
  written,
} from './kit.js'

test.use({
  viewport: { width: 1280, height: 800 },
  locale: 'en-GB',
  timezoneId: 'UTC',
  serviceDevices: { camera: 'sim-camera', stage: 'sim-stage', illumination: 'sim-light' },
})

/** The section, as Settings shows it. */
const section = (page: Page) => page.locator('.settings-tab .section')

/** The stage's position, as the service says it. */
async function position(service: Parameters<typeof read>[0]) {
  return (await read(service, 'stage', 'position')) as { x: number; y: number; z: number }
}

test('calibrates from Settings, shows what it found, and keeps a record of the seeded one’s shape', async ({
  page,
  service,
}) => {
  test.setTimeout(RUN_LIMIT.timeout + 60_000)
  await open(page, service, 'camera-stage-mapping')
  await expect(section(page)).toContainText('It isn’t calibrated yet.')
  await expect(button(section(page), 'Right')).toBeDisabled()
  await button(section(page), 'Calibrate').click()
  const asked = page.getByRole('dialog', { name: 'Calibrate' })
  await expect(asked).toContainText('Put a sample with plenty of detail under the objective')
  await button(asked, 'Calibrate').click()
  const progress = page.getByRole('dialog', { name: 'Calibrate' })
  await expect(progress).toContainText('Its progress, as the microscope tells it.')
  await expect(section(page).getByText('The camera–stage mapping is calibrated')).toBeVisible(
    RUN_LIMIT,
  )
  await expect(section(page)).toContainText('Calibrated with 1,600 × 1,200 pixel frames')
  await expect(section(page).locator('table td.number')).toHaveCount(4)
  await expect(button(section(page), 'Right')).toBeEnabled()
  // The record the server wrote reads as the seeded one does: the seeds are of its shape.
  const record = await kept(service, 'calibration.camera_stage_mapping')
  expect(record?.version).toBe(1)
  expect(shape(record?.values)).toEqual(shape(written('mapping').values))
})

test('checks the mapping by a move a quarter of the view, which the stage makes', async ({
  page,
  service,
}) => {
  await seedRecords(service, ['mapping'])
  await open(page, service, 'camera-stage-mapping')
  await expect(section(page).locator('table td.number').first()).toHaveText('−0.2400')
  const before = await position(service)
  await button(section(page), 'Right').click()
  await expect(section(page)).toContainText(
    'Moved the stage −96.0 µm along x and 0.0 µm along y: the image should have moved a quarter of the view right.',
  )
  const after = await position(service)
  expect(after.x - before.x).toBeCloseTo(-96.0, 0)
  expect(Math.abs(after.y - before.y)).toBeLessThan(1)
})

test('from the keyboard: the check moves, and Calibrate’s question is asked and shut', async ({
  page,
  service,
}) => {
  await seedRecords(service, ['mapping'])
  await open(page, service, 'camera-stage-mapping')
  const down = button(section(page), 'Down')
  await expect(down).toBeEnabled()
  await down.focus()
  await page.keyboard.press('Enter')
  await expect(section(page)).toContainText('a quarter of the view down.')
  await button(section(page), 'Calibrate').focus()
  await page.keyboard.press('Enter')
  const asked = page.getByRole('dialog', { name: 'Calibrate' })
  await expect(asked).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(asked).toBeHidden()
  await expect(button(section(page), 'Calibrate')).toBeFocused()
})

for (const theme of ['light', 'dark'] as const) {
  test(`Settings › Camera–stage mapping, seeded, looks as its baseline in the ${theme} theme, and axe finds nothing`, async ({
    page,
    service,
  }) => {
    await seedRecords(service, ['mapping'])
    await open(page, service, 'camera-stage-mapping', theme)
    await expect(section(page).locator('#settings-section-title')).toHaveText(
      'Camera–stage mapping',
    )
    await expect(section(page)).toContainText('Calibrated with 1,600 × 1,200 pixel frames')
    await expect(button(section(page), 'Right')).toBeEnabled()
    await page.mouse.move(0, 0)
    const measured = page.locator('[aria-labelledby="mapping-measured"]')
    await expect(measured).toHaveScreenshot(`mapping-measured-${theme}.png`)
    const check = page.locator('[aria-labelledby="mapping-check"]')
    await expect(check).toHaveScreenshot(`mapping-check-${theme}.png`, { stylePath: NO_LIVE_IMAGE })
    await axe(page)
    await button(section(page), 'Calibrate').click()
    const asked = page.getByRole('dialog', { name: 'Calibrate' })
    await expect(asked).toBeVisible()
    await expect(asked).toHaveScreenshot(`mapping-calibrate-${theme}.png`)
    await axe(page, '[role="dialog"]')
  })
}
