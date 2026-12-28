// Settings › Camera–stage mapping (P3.12), placed by M3's kickoff, against the service:
// tetera-server with the simulated stage and camera (e2e/api/service.ts), through the dev server.
// Until P3.12 fills it in, the section says what it will hold; its look in both themes, and axe
// finding nothing.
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

for (const theme of ['light', 'dark'] as const) {
  test(`Settings › Camera–stage mapping looks as its baseline in the ${theme} theme, and axe finds nothing`, async ({
    page,
    service,
  }) => {
    await open(page, service, 'camera-stage-mapping', theme)
    const shown = page.locator('.settings-tab .section')
    await expect(shown.locator('#settings-section-title')).toHaveText('Camera–stage mapping')
    await expect(shown).toContainText('Not built yet.')
    await page.mouse.move(0, 0)
    await expect(page.locator('main .view')).toHaveScreenshot(
      `settings-camera-stage-mapping-${theme}.png`,
    )
    await axe(page)
  })
}
