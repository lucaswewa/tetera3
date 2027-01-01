// The Slide Scan tab (P4.07) where a scan can't start, and its choice of scans, against the
// service: the simulated instrument with nothing calibrated, or with the camera–stage mapping
// alone, as a run of the mapping wrote it (seed.ts). A snake, with no mapping to find its fields
// by, and a histo scan, with no background to tell glass from sample, are each refused before
// anything moves, the workflow's words said beside the form. And the choice: every workflow in
// `scan` the service has, by name, an extension's among them, each with its blurb and its own
// settings from its panel. No scan runs, so these are the `chromium` project's, not the
// simulator's.
import { expect, test } from '../../api/service.js'
import { OWNERS, calibrate, kept, written } from './seed.js'
import {
  DEVICES,
  axe,
  choose,
  field,
  free,
  offered,
  open,
  part,
  position,
  said,
  start,
  workflow,
} from './tab.js'

test.use({
  viewport: { width: 1280, height: 800 },
  locale: 'en-GB',
  timezoneId: 'UTC',
  serviceDevices: DEVICES,
})

/** The stage's place, as the service says it, to the nearest tenth of a micrometre. */
async function where(service: Parameters<typeof position>[0]) {
  const at = await position(service)
  return [at.x, at.y, at.z].map((um) => Math.round(um * 10) / 10 + 0)
}

test('with nothing calibrated, a snake is refused before anything moves, saying to map the camera first', async ({
  page,
  service,
}) => {
  await open(page, service, { workflow: 'snake_workflow' })
  await expect(workflow(page)).toHaveText('Snake scan')
  const before = await where(service)
  await free(service)
  await start(page).click()
  await expect(said(page)).toContainText('The scan didn’t start', { timeout: 60_000 })
  await expect(said(page)).toContainText(
    'There is no camera–stage mapping for Tetera simulated camera as it is set now, so its fields can',
  )
  await expect(said(page)).toContainText('map the camera to the stage first.')
  // Said beside the form, its heading taking the focus back, the stage where it was.
  await expect(part(page, 'New scan')).toBeVisible()
  await expect(part(page, 'New scan').getByRole('heading', { name: 'New scan' })).toBeFocused()
  expect(await where(service)).toEqual(before)
  await axe(page)
  // Dismissed, it is gone.
  await part(page, 'New scan')
    .getByRole('button', { name: 'Dismiss: The scan didn’t start' })
    .click()
  await expect(said(page)).toHaveCount(0)
})

test('with a mapping and no background, the histo scan is refused, saying to measure the background', async ({
  page,
  service,
}) => {
  await calibrate(service, ['mapping'])
  // The mapping kept is the record a run of the mapping wrote, as the server reads it.
  expect(await kept(service, OWNERS.mapping)).toEqual(await written('mapping'))
  expect(await kept(service, OWNERS.background)).toBeNull()
  await open(page, service)
  await expect(workflow(page)).toHaveText('Histo scan')
  const before = await where(service)
  await free(service)
  await start(page).click()
  await expect(said(page)).toContainText('The scan didn’t start', { timeout: 60_000 })
  await expect(said(page)).toContainText(
    'There is no background for Tetera simulated camera as it is set now, to tell glass from sample: measure the background first.',
  )
  expect(await where(service)).toEqual(before)
})

test.describe('with the sample extensions', () => {
  test.use({ serviceSamples: true })

  test('the choice offers every scan the service has, an extension’s among them, each with its blurb and its settings', async ({
    page,
    service,
  }) => {
    await open(page, service)
    expect(await offered(page)).toEqual([
      'Histo scan',
      'Raster scan',
      'Scan of places',
      'Smart stack',
      'Snake scan',
      'Spiral scan',
      'Z-stack',
    ])
    // The extension's, with its blurb, its own settings and its own button's words.
    await choose(page, 'Spiral scan')
    await expect(part(page, 'New scan')).toContainText(
      'Takes frames along a spiral from where the stage is, into a scan, then goes back there.',
    )
    await expect(field(page, 'Frames')).toHaveValue('10')
    await expect(field(page, 'Spacing')).toHaveValue(/^250/)
    await expect(start(page, 'Scan')).toBeEnabled()
    await axe(page)
    // A stack, with its own.
    await choose(page, 'Z-stack')
    await expect(part(page, 'New scan')).toContainText(
      'Takes planes a step apart through z into one stack',
    )
    await expect(start(page, 'Take a z-stack')).toBeEnabled()
  })
})
