// The status indicator in a browser (P1.21), against the service: tetera-server with the simulated
// stage and camera, with a camera of a kind no extension registers, and with no device at all
// (e2e/api/service.ts). Healthy when the devices are made; Degraded, and why, when the camera
// isn't; Unknown once the service stops, and Healthy again once it is back. Its details open on a
// click and say each device, the jobs and the lock, as the service says them, and give the focus
// back as they close. Then its look at each level, and its details' look, in both themes, from a
// status held still by the test, with axe finding nothing on the page or in the dialog.
import AxeBuilder from '@axe-core/playwright'
import type { Page } from '@playwright/test'
import { API_PREFIX, expect, test, type Service } from '../../api/service.js'

type Theme = 'light' | 'dark'

// The times in the details in the reader's locale and zone: fixed, for the baselines.
test.use({ viewport: { width: 1280, height: 800 }, locale: 'en-GB', timezoneId: 'UTC' })

/** The simulated instrument's devices, as `configs/simulated.toml` names them. */
const SIMULATED = { stage: 'sim-stage', camera: 'sim-camera' }

/** How long a change of the service's may take to reach the indicator: a bound, never a wait. */
const CHANGE = 20_000

/** The app at `#/<route>` in `theme`, once the tab's heading is shown. */
async function open(page: Page, route = 'about', theme: Theme = 'light') {
  await page.addInitScript(
    (kept) => localStorage.setItem('tetera.look', kept),
    JSON.stringify({ theme, accent: 'magenta' }),
  )
  await page.goto(`/#/${route}`)
  await expect(page.getByRole('heading', { level: 1 })).toBeVisible()
}

/** What axe finds on the page, or only in `within`, for what hides the rest, as a dialog does. */
async function axe(page: Page, within?: string) {
  const builder = new AxeBuilder({ page })
  const results = await (within === undefined ? builder : builder.include(within)).analyze()
  expect(
    results.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target).join(', ')}`),
  ).toEqual([])
}

const place = (page: Page) => page.locator('[data-place="status"]')
const indicator = (page: Page) => place(page).getByRole('button', { name: /^Status: / })
/** The indicator, found while a dialog hides the rest of the page from its roles. */
const button = (page: Page) => place(page).locator('button.indicator')
const details = (page: Page) => page.getByRole('dialog', { name: 'The microscope’s status' })
const device = (page: Page, role: string) => details(page).locator(`[data-role="${role}"]`)

/** What the service itself says of the instrument. */
async function statusOf(service: Service): Promise<{
  level: string
  devices: { role: string; kind?: string | null; level: string; reasons: string[] }[]
}> {
  const answer = await fetch(`${service.url}${API_PREFIX}/status/status`)
  expect(answer.ok).toBe(true)
  return (await answer.json()) as Awaited<ReturnType<typeof statusOf>>
}

const WORDS: Record<string, string> = {
  healthy: 'Healthy',
  degraded: 'Degraded',
  fault: 'Fault',
}

test.describe('with the simulated devices', () => {
  test.use({ serviceDevices: SIMULATED })

  test('the indicator is Healthy, and its details say each device as the service does', async ({
    page,
    service,
  }) => {
    await open(page)
    await expect(indicator(page)).toHaveAccessibleName('Status: Healthy')
    await expect(indicator(page)).toHaveAttribute('aria-expanded', 'false')
    await indicator(page).click()
    await expect(details(page)).toBeVisible()
    await expect(button(page)).toHaveAttribute('aria-expanded', 'true')
    const said = await statusOf(service)
    expect(said.devices.map((one) => one.role)).toEqual(['stage', 'camera'])
    for (const one of said.devices) {
      await expect(device(page, one.role).locator('.kind')).toHaveText(one.kind ?? '')
      await expect(device(page, one.role).locator('.level')).toHaveText(WORDS[one.level] ?? '')
    }
    await expect(details(page).locator('[data-role]')).toHaveCount(said.devices.length)
    await expect(details(page).getByText('No job is running or waiting.')).toBeVisible()
    await expect(details(page).locator('[data-lock="free"]')).toHaveText(
      'Free: nothing holds the instrument.',
    )
    await details(page).getByRole('button', { name: 'Close' }).click()
    await expect(details(page)).toBeHidden()
    await expect(indicator(page)).toBeFocused()
    await expect(indicator(page)).toHaveAttribute('aria-expanded', 'false')
  })

  test('the indicator is Unknown once the service stops, and Healthy once it is back', async ({
    page,
    service,
  }) => {
    await open(page)
    await expect(indicator(page)).toHaveAccessibleName('Status: Healthy')
    await service.stop()
    await expect(indicator(page)).toHaveAccessibleName('Status: Unknown', { timeout: CHANGE })
    await indicator(page).click()
    // Unknown, its last status shown as it was last said.
    await expect(details(page).locator('[data-note]')).toHaveText(
      'The microscope doesn’t answer: this is its status as it last said it.',
    )
    await expect(device(page, 'camera').locator('.level')).toHaveText('Healthy')
    await details(page).getByRole('button', { name: 'Close' }).click()
    await service.restart()
    await expect(indicator(page)).toHaveAccessibleName('Status: Healthy', { timeout: CHANGE })
  })
})

test.describe('with a camera no extension provides', () => {
  test.use({ serviceDevices: { stage: 'sim-stage', camera: 'no-such-camera' } })

  test('the indicator is Degraded, and its details say why, as the service does', async ({
    page,
    service,
  }) => {
    await open(page)
    await expect(indicator(page)).toHaveAccessibleName('Status: Degraded')
    const said = await statusOf(service)
    const camera = said.devices.find((one) => one.role === 'camera')
    expect(camera?.level).toBe('degraded')
    expect(camera?.reasons.length).toBeGreaterThan(0)
    // The change is said to a screen reader only as it comes, not as the page opens.
    await expect(page.locator('[data-news]')).toHaveText('')
    await indicator(page).click()
    await expect(device(page, 'camera').locator('.kind')).toHaveText('no-such-camera')
    await expect(device(page, 'camera').locator('.level')).toHaveText('Degraded')
    await expect(device(page, 'camera').locator('.reasons li')).toHaveText(camera?.reasons ?? [])
    await expect(device(page, 'stage').locator('.level')).toHaveText('Healthy')
    await expect(details(page).locator('.overall strong')).toHaveText('Degraded')
  })
})

test('with no device, the indicator is Healthy, and its details say none is named', async ({
  page,
  service,
}) => {
  await open(page)
  const said = await statusOf(service)
  expect(said.devices).toEqual([])
  await expect(indicator(page)).toHaveAccessibleName(`Status: ${WORDS[said.level]}`)
  await indicator(page).click()
  await expect(details(page).getByText('The configuration names no device.')).toBeVisible()
})

/** A status of every part, held still: a degraded camera, a job running and one waiting. */
function still(level: 'healthy' | 'degraded' | 'fault') {
  const reasons = {
    healthy: [],
    degraded: ['disconnected: the cable came out'],
    fault: ['in alarm: home it to clear it'],
  }[level]
  const failing = level === 'fault' ? 'stage' : 'camera'
  return {
    level,
    devices: [
      {
        role: 'stage',
        kind: 'sim-stage',
        level: failing === 'stage' ? level : 'healthy',
        reasons: failing === 'stage' ? reasons : [],
        since: '2026-12-23T09:00:00Z',
      },
      {
        role: 'camera',
        kind: 'sim-camera',
        level: failing === 'camera' ? level : 'healthy',
        reasons: failing === 'camera' ? reasons : [],
        since: '2026-12-23T09:41:12Z',
      },
    ],
    jobs: [
      {
        id: '0193f3a2-0001-7000-8000-000000000001',
        kind: 'tetera.capture',
        title: 'Capture a stack',
        owner: 'Ada',
        state: 'running',
        submitted: '2026-12-23T09:40:00Z',
        started: '2026-12-23T09:40:02Z',
      },
      {
        id: '0193f3a2-0001-7000-8000-000000000002',
        kind: 'tetera.capture',
        title: 'Capture a burst',
        owner: 'Grace',
        state: 'queued',
        submitted: '2026-12-23T09:40:30Z',
      },
    ],
    lock: {
      holder: {
        claim: {
          work: { type: 'job', id: '0193f3a2-0001-7000-8000-000000000001' },
          kind: 'tetera.capture',
          title: 'Capture a stack',
          owner: 'Ada',
        },
        since: { mono: 2_000, utc: '2026-12-23T09:40:02Z' },
        depth: 1,
      },
      waiting: [
        {
          work: { type: 'job', id: '0193f3a2-0001-7000-8000-000000000002' },
          kind: 'tetera.capture',
          title: 'Capture a burst',
          owner: 'Grace',
        },
      ],
    },
    at: '2026-12-23T09:41:12Z',
  }
}

for (const theme of ['light', 'dark'] as const) {
  test.describe(`in ${theme}`, () => {
    test.use({ serviceDevices: SIMULATED })

    test('the indicator looks as its baselines at each level, and axe finds nothing', async ({
      page,
      service,
    }) => {
      expect(service.running).toBe(true)
      // The status the page reads, held still; unread, for Unknown.
      let answer: ReturnType<typeof still> | undefined = still('healthy')
      await page.route(`**${API_PREFIX}/status/status`, (route) =>
        answer === undefined
          ? route.fulfill({
              status: 503,
              contentType: 'application/problem+json',
              body: JSON.stringify({ title: 'Unavailable', status: 503, detail: 'held still' }),
            })
          : route.fulfill({ json: answer }),
      )
      await open(page, 'about', theme)
      await page.mouse.move(640, 400)
      for (const level of ['healthy', 'degraded', 'fault', 'unknown'] as const) {
        answer = level === 'unknown' ? undefined : still(level)
        const word = level === 'unknown' ? 'Unknown' : WORDS[level]
        await expect(indicator(page)).toHaveAccessibleName(`Status: ${word}`, { timeout: CHANGE })
        await expect(place(page)).toHaveScreenshot(`indicator-${level}-${theme}.png`)
      }
      answer = still('degraded')
      await expect(indicator(page)).toHaveAccessibleName('Status: Degraded', { timeout: CHANGE })
      await axe(page)
    })

    test('the details look as their baseline, and axe finds nothing', async ({ page, service }) => {
      expect(service.running).toBe(true)
      await page.route(`**${API_PREFIX}/status/status`, (route) =>
        route.fulfill({ json: still('degraded') }),
      )
      await open(page, 'about', theme)
      await expect(indicator(page)).toHaveAccessibleName('Status: Degraded')
      await indicator(page).click()
      await expect(details(page).locator('[data-lock="held"]')).toBeVisible()
      await expect(details(page)).toHaveScreenshot(`details-${theme}.png`)
      await axe(page, '[role="dialog"]')
    })
  })
}
