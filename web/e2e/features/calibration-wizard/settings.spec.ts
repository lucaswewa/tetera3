// Settings › Calibration (P3.09), against the service: tetera-server with the simulated stage and
// camera (e2e/api/service.ts), through the dev server, with nothing calibrated: each calibration
// said to be missing, and why; its look in both themes, and axe finding nothing. Every test's
// page has the wizard kept from opening by itself, unless its storage said already. The
// section's states from records, and the wizard opened from it, are wizard.spec.ts's.
import AxeBuilder from '@axe-core/playwright'
import type { Page } from '@playwright/test'
import { expect, test, type Service } from '../../api/service.js'

test.use({
  viewport: { width: 1280, height: 800 },
  locale: 'en-GB',
  timezoneId: 'UTC',
  serviceDevices: { stage: 'sim-stage', camera: 'sim-camera' },
})

/**
 * The first wait after the page opens: the dev server may be transforming the tab's modules for
 * the first time, and the service starting its devices, so it is never the tightest.
 */
const FIRST_LOAD = { timeout: 30_000 }

/**
 * Settings at `section`, against `service`, in `theme`, kept before the page loads, once the
 * service has described its Things: the pane lists Simulation only then.
 */
async function open(page: Page, service: Service, section: string, theme: 'light' | 'dark') {
  expect(service.running).toBe(true)
  await page.addInitScript(
    (kept) => localStorage.setItem('tetera.look', kept),
    JSON.stringify({ theme, accent: 'magenta' }),
  )
  await page.goto(`/#/settings/${section}`)
  const pane = page.getByRole('navigation', { name: 'Settings’ sections' })
  await expect(pane.getByRole('link', { name: 'Simulation', exact: true })).toBeVisible(FIRST_LOAD)
}

/** What axe finds on the page. */
async function axe(page: Page) {
  const results = await new AxeBuilder({ page }).analyze()
  expect(
    results.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target).join(', ')}`),
  ).toEqual([])
}

test('every test’s page keeps the wizard from opening by itself, unless it said already', async ({
  page,
  service,
}) => {
  expect(service.running).toBe(true)
  const said = () => page.evaluate(() => localStorage.getItem('tetera.calibration-wizard'))
  await page.goto('/#/settings/calibration')
  expect(await said()).toBe('off')
  await page.evaluate(() => localStorage.setItem('tetera.calibration-wizard', 'on'))
  await page.reload()
  expect(await said()).toBe('on')
})

for (const theme of ['light', 'dark'] as const) {
  test(`Settings › Calibration looks as its baseline in the ${theme} theme, and axe finds nothing`, async ({
    page,
    service,
  }) => {
    await open(page, service, 'calibration', theme)
    const shown = page.locator('.settings-tab .section')
    await expect(shown.locator('#settings-section-title')).toHaveText('Calibration')
    await expect(shown.locator('.entry .state')).toHaveText([
      'Not calibrated: The z direction isn’t confirmed yet.',
      'Not calibrated: The range isn’t measured yet.',
      'Not calibrated: The camera isn’t calibrated yet.',
      'Not calibrated: The camera isn’t mapped to the stage yet.',
    ])
    await expect(shown.getByRole('button', { name: 'Calibrate…' })).toBeEnabled()
    await page.mouse.move(0, 0)
    await expect(page.locator('main .view')).toHaveScreenshot(`settings-calibration-${theme}.png`)
    await axe(page)
  })
}
