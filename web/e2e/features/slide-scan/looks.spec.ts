// The Slide Scan tab's looks (P4.07), in both themes, against the service: its form as the
// service serves the snake's panel, the live image hidden beside it; a scan going, its mosaic
// growing, outlined; and a scan ended, stitched. A scan's lines, times and mosaic change from one
// run to the next, so the page is given a 2 × 2 snake as the server said it (fixed.ts), and its
// clock is held, for the times it says. Axe finds nothing in each.
import type { Page } from '@playwright/test'
import { expect, test } from '../../api/service.js'
import { DONE, GOING, given } from './fixed.js'
import {
  DEVICES,
  NO_LIVE_IMAGE,
  axe,
  fact,
  field,
  link,
  mosaic,
  open,
  part,
  said,
  start,
  view,
  workflow,
} from './tab.js'

test.use({
  viewport: { width: 1280, height: 800 },
  locale: 'en-GB',
  timezoneId: 'UTC',
  serviceDevices: DEVICES,
})

/** The pointer moved off the page, and its tooltips gone. */
async function away(page: Page) {
  await page.mouse.move(1279, 799)
  await expect(page.getByRole('tooltip')).toHaveCount(0)
}

const NAME = 'Snake scan 2027-01-01 19:02:08 UTC'

for (const theme of ['light', 'dark'] as const) {
  test.describe(`in ${theme}`, () => {
    test('its form and a scan going look as their baselines, and axe finds nothing', async ({
      page,
      service,
    }) => {
      await given(page, GOING)
      await open(page, service, { theme, workflow: 'snake_workflow' })
      await expect(workflow(page)).toHaveText('Snake scan')
      await expect(field(page, 'Columns')).toHaveValue('3')
      await expect(field(page, 'Rows')).toHaveValue('2')
      await away(page)
      // The live image's frames change from one moment to the next: it is hidden.
      await expect(view(page)).toHaveScreenshot(`form-${theme}.png`, { stylePath: NO_LIVE_IMAGE })
      await axe(page)
      await start(page).click()
      await expect(part(page, 'Scanning')).toBeVisible()
      await expect(fact(page, 'name')).toHaveText(NAME)
      await expect(fact(page, 'taken')).toHaveText('2 of 4')
      await expect(fact(page, 'ran')).toHaveText('0:00:16')
      await expect(mosaic(page).getByRole('img')).toBeVisible()
      await expect(mosaic(page).locator('[data-outlines] rect')).toHaveCount(2)
      await expect(mosaic(page).locator('figcaption .drawn')).toHaveText('2 images drawn')
      await expect(page.locator('.slide-scan-tab .live-image')).toHaveCount(0)
      await away(page)
      await expect(view(page)).toHaveScreenshot(`scanning-${theme}.png`)
      await axe(page)
    })

    test('a scan ended looks as its baseline, and axe finds nothing', async ({ page, service }) => {
      await given(page, DONE)
      await open(page, service, { theme, workflow: 'snake_workflow' })
      await start(page).click()
      const ended = part(page, 'Scan ended')
      await expect(ended).toBeVisible()
      await expect(said(page)).toContainText(
        'Scanned 4 sites, taking 4 images in 30.8 s: every site was visited; stitched.',
      )
      await expect(fact(page, 'name')).toHaveText(NAME)
      await expect(fact(page, 'ran')).toHaveText('0:00:36')
      await expect(link(ended, 'Open the stitched image')).toBeVisible()
      await expect(mosaic(page).locator('[data-outlines] rect')).toHaveCount(4)
      await expect(mosaic(page).locator('figcaption .drawn')).toHaveText(
        '4 images drawn: the scan has finished',
      )
      await away(page)
      await expect(view(page)).toHaveScreenshot(`ended-${theme}.png`)
      await axe(page)
    })
  })
}
