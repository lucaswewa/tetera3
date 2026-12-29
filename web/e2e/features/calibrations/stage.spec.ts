// Settings › Stage's measurements (P3.12), against the service: tetera-server with the simulated
// stage, camera and light (e2e/api/service.ts), through the dev server. The range of motion
// measured from Settings within a bound, each end found at the bound said to be a limit; the
// stage recentred and its zero set with the user's word; the backlash of a simulated stage with
// play measured, and applied as its `backlash_steps` with the user's word, from the keyboard;
// and its looks, seeded, in both themes, with axe finding nothing, its dialogs' too.
import type { Page } from '@playwright/test'
import { expect, test, type Service } from '../../api/service.js'
import {
  RUN_LIMIT,
  axe,
  button,
  open,
  part,
  read,
  seedRecords,
  seedSettings,
  write,
} from './kit.js'

test.use({
  viewport: { width: 1280, height: 800 },
  locale: 'en-GB',
  timezoneId: 'UTC',
  serviceDevices: { camera: 'sim-camera', stage: 'sim-stage', illumination: 'sim-light' },
})

const range = (page: Page) => part(page, 'settings-stage-range')
const backlash = (page: Page) => part(page, 'settings-stage-backlash')

/** Asks `label`'s question in `within`, and answers it yes. */
async function run(page: Page, within: ReturnType<typeof part>, label: string) {
  await button(within, label).click()
  const asked = page.getByRole('dialog', { name: label })
  await expect(asked).toBeVisible()
  await button(asked, label).click()
}

/**
 * The simulated stage given play along x and y, as its own settings' conditions for calibration
 * give it: kept in the data root, as the stage reads them as the service starts.
 */
const withPlay = (service: Service) =>
  seedSettings(service, [
    { owner: 'device.sim-stage', version: 1, values: { x_play_um: 4, y_play_um: 2 } },
  ])

test('measures the range of motion within its bound, each end at the bound said as a limit', async ({
  page,
  service,
}) => {
  test.setTimeout(RUN_LIMIT.timeout + 60_000)
  // The search's bound, as Settings › Calibration sets it: the simulated stage travels 100 mm.
  await write(service, 'range_of_motion', 'bound_um', 1200)
  await open(page, service, 'stage')
  await expect(range(page)).toContainText('It isn’t measured yet.')
  await run(page, range(page), 'Measure the range of motion')
  await expect(range(page).getByText('The range of motion is measured')).toBeVisible(RUN_LIMIT)
  const axes = range(page).locator('li')
  await expect(axes).toHaveCount(2)
  await expect(axes.first()).toContainText(
    'x: 2,400.0 µm, 7,680 steps, from −1,200.0 µm, at the search’s bound: a limit, not the stage’s end',
  )
  await expect(axes.last()).toContainText('at the search’s bound: a limit, not the stage’s end')
})

test('recentres the stage, and sets its zero there with the user’s word', async ({
  page,
  service,
}) => {
  await seedRecords(service, ['stage'])
  await open(page, service, 'stage')
  await expect(range(page)).toContainText('its middle at −100.0 µm')
  await run(page, range(page), 'Recentre')
  const asked = page.getByRole('dialog', { name: 'Set the zero here?' })
  await expect(asked).toBeVisible(RUN_LIMIT)
  await expect
    .poll(async () => ((await read(service, 'stage', 'position')) as { x: number }).x)
    .toBeCloseTo(-100, 0)
  await button(asked, 'Set the zero').click()
  await expect(range(page).getByText('The zero is set')).toBeVisible()
  const now = (await read(service, 'stage', 'position')) as { x: number; y: number }
  expect(now.x).toBeCloseTo(0, 0)
  expect(now.y).toBeCloseTo(0, 0)
})

test('measures the backlash of a stage with play, and applies it from the keyboard', async ({
  page,
  service,
}) => {
  test.setTimeout(RUN_LIMIT.timeout + 60_000)
  await withPlay(service)
  await open(page, service, 'stage')
  await run(page, backlash(page), 'Measure the backlash')
  await expect(backlash(page).getByText('The backlash is measured')).toBeVisible(RUN_LIMIT)
  await expect(backlash(page)).toContainText('turning back, x loses 4.0 µm, 13 steps')
  const apply = button(backlash(page), 'Apply it')
  await apply.focus()
  await page.keyboard.press('Enter')
  const asked = page.getByRole('dialog', { name: 'Compensate for the backlash?' })
  await expect(asked).toBeVisible()
  await button(asked, 'Apply it').focus()
  await page.keyboard.press('Enter')
  await expect(backlash(page).getByText('The backlash is compensated')).toBeVisible()
  await expect.poll(() => read(service, 'stage', 'backlash_steps')).toEqual({ x: 13, y: 6, z: 0 })
  await expect(backlash(page)).toContainText('as measured')
})

for (const theme of ['light', 'dark'] as const) {
  test(`Settings › Stage’s measurements, seeded, look as their baselines in the ${theme} theme, and axe finds nothing`, async ({
    page,
    service,
  }) => {
    await seedRecords(service, ['stage'])
    await open(page, service, 'stage', theme)
    await expect(range(page)).toContainText('its middle at −100.0 µm')
    await expect(backlash(page)).toContainText('The stage compensates now by 0 steps along x')
    await page.mouse.move(0, 0)
    await expect(range(page)).toHaveScreenshot(`stage-range-${theme}.png`)
    await expect(backlash(page)).toHaveScreenshot(`stage-backlash-${theme}.png`)
    await axe(page)
    for (const [within, label, title] of [
      [range(page), 'Recentre', 'Recentre'],
      [backlash(page), 'Apply it', 'Compensate for the backlash?'],
    ] as const) {
      await button(within, label).click()
      const asked = page.getByRole('dialog', { name: title })
      await expect(asked).toBeVisible()
      await page.mouse.move(0, 0)
      await expect(asked).toHaveScreenshot(
        `stage-${label.toLowerCase().replace(/[^a-z]+/g, '-')}-${theme}.png`,
      )
      await axe(page, '[role="dialog"]')
      await button(asked, 'Cancel').click()
      await expect(asked).toBeHidden()
    }
  })
}
