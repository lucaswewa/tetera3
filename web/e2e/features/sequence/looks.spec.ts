// The Sequence tab's looks (P4.08), in both themes, against the service: its form as the service
// serves the workflow's panel, the live image masked beside it; a run going; and a run ended. A
// run's lines, times and frames change from one run to the next, so the page is given two runs
// as the server said them (fixed.ts), and its clock is held, for the times it says. Axe finds
// nothing in each.
import type { Page } from '@playwright/test'
import { expect, test } from '../../api/service.js'
import { DONE, GOING, given } from './fixed.js'
import { DEVICES, axe, fact, latest, open, part, plan, said, start, view } from './tab.js'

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

/** The live image masked: its frames change from one moment to the next. */
const masked = (page: Page) => ({ mask: [page.locator('.live-image')] })

for (const theme of ['light', 'dark'] as const) {
  test.describe(`in ${theme}`, () => {
    test('its form and a run going look as their baselines, and axe finds nothing', async ({
      page,
      service,
    }) => {
      await given(page, GOING)
      await open(page, service, theme)
      await expect(plan(page)).toHaveText('21 frames, one every 30 s for 10 min 00 s.')
      await away(page)
      await expect(view(page)).toHaveScreenshot(`form-${theme}.png`, masked(page))
      await axe(page)
      await start(page).click()
      await expect(part(page, 'Running')).toBeVisible()
      await expect(fact(page, 'name')).toHaveText('check-cancel')
      await expect(fact(page, 'taken')).toHaveText('1 of 21')
      await expect(fact(page, 'ran')).toHaveText('0:00:45')
      await expect(fact(page, 'left')).toHaveText('0:09:15')
      await expect(latest(page).getByRole('img')).toBeVisible()
      await expect(latest(page).locator('figcaption')).toHaveText('Point 0, at 0:00:29')
      await away(page)
      await expect(view(page)).toHaveScreenshot(`running-${theme}.png`)
      await axe(page)
    })

    test('a run ended looks as its baseline, and axe finds nothing', async ({ page, service }) => {
      await given(page, DONE)
      await open(page, service, theme)
      await start(page).click()
      await expect(part(page, 'Sequence ended')).toBeVisible()
      await expect(said(page)).toContainText(
        'Took 3 frames of its 3 points in 3.1 s, skipping none.',
      )
      await expect(fact(page, 'name')).toHaveText('check')
      await expect(latest(page).locator('figcaption')).toHaveText('Point 2, at 0:00:02')
      await expect(latest(page).getByRole('img')).toBeVisible()
      await away(page)
      await expect(view(page)).toHaveScreenshot(`ended-${theme}.png`)
      await axe(page)
    })
  })
}
