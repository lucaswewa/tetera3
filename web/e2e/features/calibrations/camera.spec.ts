// Settings › Camera's calibration (P3.12), against the service: tetera-server with the simulated
// camera, stage and light (e2e/api/service.ts), through the dev server. The camera's calibration
// run from Settings on the simulator's clear glass, and what it found shown, its record of the
// seeded one's shape; the flat, the white balance and the background, each from its own part;
// the darks taken with the light switched off and on again after; a colour
// matrix with no white balance refused, said with why; one fitted on the colour chart, after the
// exposure the seeded calibration settled on is set again with the user's word; a part taken out
// of the set; denoising chosen for the live view, and none; from the keyboard; and its looks,
// seeded, in both themes, with axe finding nothing, on each part and its dialogs.
import type { Page } from '@playwright/test'
import { expect, test, type Service } from '../../api/service.js'
import {
  RUN_LIMIT,
  WITH_A_RUN,
  axe,
  button,
  kept,
  open,
  part,
  read,
  seedRecords,
  shape,
  write,
  written,
} from './kit.js'

test.use({
  viewport: { width: 1280, height: 800 },
  locale: 'en-GB',
  timezoneId: 'UTC',
  serviceDevices: { camera: 'sim-camera', stage: 'sim-stage', illumination: 'sim-light' },
})

const calibration = (page: Page) => part(page, 'settings-camera-calibration')
const parts = (page: Page) => part(page, 'settings-camera-parts')
const piece = (page: Page, id: string) => part(page, `settings-camera-${id}`)
const denoising = (page: Page) => part(page, 'settings-denoising')

/** Asks `label`'s question in `within`, answers it yes, and gives its progress's dialog. */
async function run(page: Page, within: ReturnType<typeof part>, label: string) {
  await button(within, label).click()
  const asked = page.getByRole('dialog', { name: label })
  await expect(asked).toBeVisible()
  await button(asked, label).click()
  return asked
}

/** The simulated slide's kind, chosen as Settings › Simulation chooses it. */
const slide = (service: Service, kind: string) => write(service, 'simulation', 'sample_type', kind)

test('runs the camera’s calibration on clear glass, shows what it found, and keeps its record', async ({
  page,
  service,
}) => {
  test.setTimeout(WITH_A_RUN)
  await slide(service, 'glass')
  await open(page, service, 'camera')
  await expect(calibration(page)).toContainText('It isn’t calibrated yet.')
  const progress = await run(page, calibration(page), 'Run the camera’s calibration')
  await expect(progress).toContainText('Its progress, as the microscope tells it.')
  await axe(page, '[role="dialog"]')
  await expect(calibration(page).getByText('The camera is calibrated')).toBeVisible(RUN_LIMIT)
  await expect(calibration(page)).toContainText('Calibrated with 1,600 × 1,200 pixel frames')
  await expect(calibration(page).locator('.steps li')).toHaveCount(3)
  await expect(piece(page, 'white-balance')).toContainText('Its gains: red ×')
  await expect(piece(page, 'background')).toContainText('binned pixels')
  const record = await kept(service, 'calibration.camera')
  expect(record?.version).toBe(1)
  expect(shape(record?.values)).toEqual(shape(written('camera').values))
})

test('takes a flat, a white balance and the background, each from its own part, on clear glass', async ({
  page,
  service,
}) => {
  test.setTimeout(WITH_A_RUN)
  await slide(service, 'glass')
  await open(page, service, 'camera')
  for (const [id, label, done, found] of [
    ['flat', 'Take a flat', 'The flat is taken', 'A master flat at'],
    ['white-balance', 'Take a white balance', 'The white balance is taken', 'Its gains: red ×'],
    ['background', 'Measure the background', 'The background is measured', 'binned pixels'],
  ] as const) {
    await run(page, piece(page, id), label)
    await expect(piece(page, id).getByText(done)).toBeVisible(RUN_LIMIT)
    await expect(piece(page, id)).toContainText(found)
  }
  await expect(parts(page)).toContainText('The current set is set 1, version 2')
})

test('takes darks with the light switched off, and on again once they are taken', async ({
  page,
  service,
}) => {
  test.setTimeout(WITH_A_RUN)
  await open(page, service, 'camera')
  await button(piece(page, 'dark'), 'Take darks').click()
  const asked = page.getByRole('dialog', { name: 'Take darks' })
  await expect(asked).toContainText('The light is on: it is switched off for the darks')
  await button(asked, 'Take darks').click()
  await expect(piece(page, 'dark').getByText('The darks are taken')).toBeVisible(RUN_LIMIT)
  await expect(piece(page, 'dark')).toContainText('10 ms, gain 1, 16 frames')
  await expect(piece(page, 'dark')).toContainText('The live view subtracts the one at 10 ms')
  await expect
    .poll(() => read(service, 'illumination', 'light'))
    .toEqual([expect.objectContaining({ channel: 'transmitted', on: true })])
})

test('a colour matrix with no white balance is refused, said with why', async ({
  page,
  service,
}) => {
  await open(page, service, 'camera')
  await run(page, piece(page, 'colour'), 'Fit a colour matrix')
  await expect(piece(page, 'colour').getByText('Couldn’t fit a colour matrix')).toBeVisible(
    RUN_LIMIT,
  )
  await expect(piece(page, 'colour')).toContainText(
    'The colour matrix is fitted to white-balanced colours',
  )
})

test('fits a colour matrix on the chart, the camera set first as its seeded calibration settled', async ({
  page,
  service,
}) => {
  test.setTimeout(WITH_A_RUN)
  await seedRecords(service, ['camera', 'background', 'sets'])
  await slide(service, 'colour_chart')
  await open(page, service, 'camera')
  await expect(calibration(page)).toContainText('The camera is at 10 ms, gain 1 now')
  await button(calibration(page), 'Set them as calibrated').click()
  const asked = page.getByRole('dialog', { name: 'Set the camera as calibrated?' })
  await button(asked, 'Set them').click()
  await expect(calibration(page).getByText('The camera is set as calibrated')).toBeVisible()
  await expect.poll(() => read(service, 'camera', 'exposure')).toBe(15.57)
  await run(page, piece(page, 'colour'), 'Fit a colour matrix')
  await expect(piece(page, 'colour').getByText('The colour matrix is fitted')).toBeVisible(
    RUN_LIMIT,
  )
  await expect(piece(page, 'colour')).toContainText('Fitted after the white balance: the chart’s')
  await expect(parts(page)).toContainText('The current set is set 1, version 5')
})

test('takes the colour matrix out of the set, and the live view’s colours are the camera’s', async ({
  page,
  service,
}) => {
  await seedRecords(service, ['camera', 'background', 'sets'])
  await open(page, service, 'camera')
  await expect(piece(page, 'colour')).toContainText('Fitted after the white balance')
  const asked = await run(page, piece(page, 'colour'), 'Take it out')
  await expect(asked).toBeHidden(RUN_LIMIT)
  await expect(piece(page, 'colour')).toContainText(
    'None: the live view’s colours are the camera’s.',
    RUN_LIMIT,
  )
  const sets = (await kept(service, 'calibration.sets'))?.values as {
    sets: { versions: { colour_matrix?: unknown }[] }[]
  }
  expect(sets.sets[0]?.versions.at(-1)?.colour_matrix ?? null).toBeNull()
})

test('chooses a denoiser for the live view, from the keyboard, and none', async ({
  page,
  service,
}) => {
  await open(page, service, 'camera')
  const chooser = denoising(page).getByRole('combobox', { name: 'Denoiser' })
  await expect(chooser).toHaveText('None')
  await chooser.focus()
  await page.keyboard.press('Enter')
  await page.getByRole('option', { name: 'Temporal mean', exact: true }).focus()
  await page.keyboard.press('Enter')
  await expect
    .poll(() => read(service, 'preview', 'live_node'))
    .toEqual({ node: 'tetera.isp.temporal_mean', parameters: { window: 4 } })
  const window = denoising(page).getByRole('spinbutton', { name: 'Frames averaged' })
  await window.fill('8')
  await window.press('Enter')
  await expect
    .poll(() => read(service, 'preview', 'live_node'))
    .toEqual({ node: 'tetera.isp.temporal_mean', parameters: { window: 8 } })
  await chooser.click()
  await page.getByRole('option', { name: 'None', exact: true }).click()
  await expect.poll(() => read(service, 'preview', 'live_node')).toBeNull()
})

test('from the keyboard: a part’s question is asked, shut by Escape, and runs nothing', async ({
  page,
  service,
}) => {
  await open(page, service, 'camera')
  const take = button(piece(page, 'white-balance'), 'Take a white balance')
  await take.focus()
  await page.keyboard.press('Enter')
  const asked = page.getByRole('dialog', { name: 'Take a white balance' })
  await expect(asked).toBeVisible()
  await expect(button(asked, 'Cancel')).toBeFocused()
  await page.keyboard.press('Escape')
  await expect(asked).toBeHidden()
  await expect(take).toBeFocused()
  await expect(piece(page, 'white-balance')).toContainText('None: the live view balances no')
})

for (const theme of ['light', 'dark'] as const) {
  test(`Settings › Camera’s calibration, seeded, looks as its baseline in the ${theme} theme, and axe finds nothing`, async ({
    page,
    service,
  }) => {
    await seedRecords(service, ['camera', 'background', 'sets'])
    await page.setViewportSize({ width: 1280, height: 1800 })
    await open(page, service, 'camera', theme)
    await expect(calibration(page)).toContainText('The camera is at 10 ms, gain 1 now')
    await expect(parts(page)).toContainText('The current set is set 1, version 4')
    await expect(piece(page, 'background')).toContainText('binned pixels')
    await expect(denoising(page).getByRole('combobox', { name: 'Denoiser' })).toHaveText('None')
    await page.mouse.move(0, 0)
    await expect(calibration(page)).toHaveScreenshot(`camera-calibration-${theme}.png`)
    await expect(parts(page)).toHaveScreenshot(`camera-parts-${theme}.png`)
    await expect(denoising(page)).toHaveScreenshot(`camera-denoising-${theme}.png`)
    await axe(page)
    for (const [within, label, title] of [
      [piece(page, 'dark'), 'Take darks', 'Take darks'],
      [calibration(page), 'Set them as calibrated', 'Set the camera as calibrated?'],
      [piece(page, 'colour'), 'Take it out', 'Take it out'],
    ] as const) {
      await button(within, label).click()
      const asked = page.getByRole('dialog', { name: title })
      await expect(asked).toBeVisible()
      await page.mouse.move(0, 0)
      const name = label.toLowerCase().replace(/[^a-z]+/g, '-')
      await expect(asked).toHaveScreenshot(`camera-${name}-${theme}.png`)
      await axe(page, '[role="dialog"]')
      await button(asked, 'Cancel').click()
      await expect(asked).toBeHidden()
    }
  })
}
