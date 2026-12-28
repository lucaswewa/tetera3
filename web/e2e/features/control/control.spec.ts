// The Control tab in a browser (P1.26), against the service: tetera-server with the simulated
// stage and camera (e2e/api/service.ts), through the dev server.
//
// The stage moves by the D-pad, a step a tap and on while held; by the arrow keys and Page Up and
// Page Down, the same; by the wheel over the live image; to a position typed; and home, once
// asked. Home is set where it is. The camera's exposure and gain are written as they are typed;
// a capture is kept, and its picture offered. The tab's keys are listed in the `?` dialog, and
// move nothing while it is open. Then its look in both themes, the live image masked, and its
// confirmation, with axe finding nothing in either; and so for the alarm of a stage that can't
// home, the simulated stage's capabilities read as one's, and its confirmation to unlock it,
// which runs `home` (P2.28). Each wait is for what the page shows, or for what the service says,
// never for a time.
import { fileURLToPath } from 'node:url'
import AxeBuilder from '@axe-core/playwright'
import type { Locator, Page } from '@playwright/test'
import { API_PREFIX, expect, test, type Service } from '../../api/service.js'

type Theme = 'light' | 'dark'
type Axis = 'x' | 'y' | 'z'
const AXES = ['x', 'y', 'z'] as const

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
 * The Control tab, in `theme`, against `service`, once it shows where the stage is: at the origin,
 * as it starts.
 */
async function open(page: Page, service: Service, theme: Theme = 'light') {
  expect(service.running).toBe(true)
  await page.addInitScript(
    (kept) => localStorage.setItem('tetera.look', kept),
    JSON.stringify({ theme, accent: 'magenta' }),
  )
  await page.goto('/#/control')
  await expect(axis(page, 'x')).toHaveText('x 0.0', FIRST_LOAD)
  await expect(axis(page, 'y')).toHaveText('y 0.0')
  await expect(axis(page, 'z')).toHaveText('z 0.0')
}

/**
 * The stylesheet applied while the confirmation's screenshots are taken: the live image hidden, as
 * the dialog's rounded corners are drawn over its frames, which change.
 */
const NO_LIVE_IMAGE = fileURLToPath(new URL('no-live-image.css', import.meta.url))

/** What axe finds on the page, or only in `within`, for what hides the rest, as a dialog does. */
async function axe(page: Page, within?: string) {
  const builder = new AxeBuilder({ page })
  const results = await (within === undefined ? builder : builder.include(within)).analyze()
  expect(
    results.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target).join(', ')}`),
  ).toEqual([])
}

const view = (page: Page) => page.locator('main .view')
const part = (page: Page, name: string) => page.getByRole('region', { name, exact: true })
const axis = (page: Page, name: Axis) => page.locator(`.where [data-axis="${name}"]`)
const doing = (page: Page) => part(page, 'Stage').locator('.doing')
const button = (within: Page | Locator, name: string) =>
  within.getByRole('button', { name, exact: true })
const moveTo = (page: Page, name: Axis) =>
  page.getByRole('group', { name: 'Move to' }).getByLabel(name, { exact: true })

/** Where the line says the stage is along `name`, µm. */
async function shownAt(page: Page, name: Axis): Promise<number> {
  const text = (await axis(page, name).textContent()) ?? ''
  return Number(text.replace(name, '').replace('\u2212', '-').trim())
}

/** What the service says of `property` of `thing`, asked straight. */
async function read(service: Service, thing: string, property: string): Promise<unknown> {
  const answer = await fetch(`${service.url}${API_PREFIX}/${thing}/${property}`)
  return answer.json()
}

/** Puts the stage in alarm, as a hard limit does, by the simulation's fault. */
async function hardLimit(service: Service) {
  const started = await fetch(`${service.url}${API_PREFIX}/simulation/inject`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ fault: 'stage_hard_limit' }),
  })
  expect(started.status, await started.clone().text()).toBe(201)
}

/** `um` as the line shows it, with a hyphen for a minus: to a tenth, and never −0.0. */
const tenths = (um: number) => um.toFixed(1).replace(/^-(0\.0)$/, '$1')

/**
 * The stage still, as the line and the service say, and the line showing where the service says
 * it is. The line says it is moving while a jog is on its way, a stop too, as the stage is still
 * for a moment while a jog halts the one before it (P1.26's notes, "After the stage's test saw a
 * jog after its stop").
 */
async function stopped(page: Page, service: Service) {
  await expect(doing(page)).toHaveText('')
  await expect
    .poll(async () => {
      const state = await read(service, 'stage', 'state')
      if (state !== 'idle') return `the stage ${String(state)}`
      const at = (await read(service, 'stage', 'position')) as Record<Axis, number>
      const said = AXES.map((name) => tenths(at[name])).join(' ')
      const shown = (await Promise.all(AXES.map((name) => shownAt(page, name)))).map(tenths)
      return shown.join(' ') === said ? 'where it is' : `${shown.join(' ')}, not ${said}`
    })
    .toBe('where it is')
}

test.describe('the stage', () => {
  test('moves a step for each tap of the D-pad, and on while a button is held', async ({
    page,
    service,
  }) => {
    await open(page, service)
    const pad = page.getByRole('group', { name: 'Move the stage' })
    await button(pad, 'Move right').click()
    await expect(axis(page, 'x')).toHaveText('x 100.0')
    await button(pad, 'Focus up').click()
    await expect(axis(page, 'z')).toHaveText('z 5.0')
    await button(pad, 'Move up').click()
    await expect(axis(page, 'y')).toHaveText('y \u2212100.0')

    // Held, it moves on past where a step and the first renewal take it, and stops as let go.
    await button(pad, 'Move down').hover()
    await page.mouse.down()
    await expect(doing(page)).toHaveText('Moving…')
    await expect.poll(() => shownAt(page, 'y')).toBeGreaterThanOrEqual(900)
    await page.mouse.up()
    await stopped(page, service)
  })

  test('moves by the arrow keys and Page Up and Down, and on while one is held', async ({
    page,
    service,
  }) => {
    await open(page, service)
    for (const [key, name, shown] of [
      ['ArrowRight', 'x', 'x 100.0'],
      ['ArrowLeft', 'x', 'x 0.0'],
      ['ArrowDown', 'y', 'y 100.0'],
      ['ArrowUp', 'y', 'y 0.0'],
      ['PageUp', 'z', 'z 5.0'],
      ['PageDown', 'z', 'z 0.0'],
    ] as const) {
      await page.keyboard.press(key)
      await expect(axis(page, name)).toHaveText(shown)
      await stopped(page, service)
    }

    await page.keyboard.down('ArrowRight')
    await expect(doing(page)).toHaveText('Moving…')
    await expect.poll(() => shownAt(page, 'x')).toBeGreaterThanOrEqual(1_100)
    await page.keyboard.up('ArrowRight')
    await stopped(page, service)
    const x = await shownAt(page, 'x')
    await page.keyboard.press('PageUp')
    await expect(axis(page, 'z')).toHaveText('z 5.0')
    expect(await shownAt(page, 'x'), 'it stayed where it stopped').toBe(x)
  })

  test('focuses with the wheel over the live image, a step a notch', async ({ page, service }) => {
    await open(page, service)
    const image = await page.locator('.control-tab > .image').boundingBox()
    if (image === null) throw new Error('the live image isn’t shown')
    await page.mouse.move(image.x + image.width / 2, image.y + image.height / 2)
    await page.mouse.wheel(0, -100)
    await expect(axis(page, 'z')).toHaveText('z 5.0')
    await page.mouse.wheel(0, 300)
    await expect(axis(page, 'z')).toHaveText('z \u221210.0')
    await stopped(page, service)
  })

  test('moves to where it is told, sets home there, and moves home once that is confirmed', async ({
    page,
    service,
  }) => {
    await open(page, service)
    await moveTo(page, 'x').fill('1500')
    await moveTo(page, 'y').fill('-2000')
    await moveTo(page, 'z').fill('250')
    await moveTo(page, 'z').press('Enter')
    await expect(axis(page, 'x')).toHaveText('x 1500.0')
    await expect(axis(page, 'y')).toHaveText('y \u22122000.0')
    await expect(axis(page, 'z')).toHaveText('z 250.0')
    await stopped(page, service)

    await button(page, 'Set home').click()
    await expect(axis(page, 'x')).toHaveText('x 0.0')
    await expect(axis(page, 'y')).toHaveText('y 0.0')
    await expect(axis(page, 'z')).toHaveText('z 0.0')
    await expect(moveTo(page, 'x')).toHaveValue('0')

    await button(page, 'Move right').click()
    await expect(axis(page, 'x')).toHaveText('x 100.0')
    await button(page, 'Move home').click()
    const asked = page.getByRole('dialog', { name: 'Move to (0, 0, 0)?' })
    await expect(asked).toBeVisible()
    await button(asked, 'Cancel').click()
    await expect(asked).toBeHidden()
    await expect(axis(page, 'x')).toHaveText('x 100.0')

    await button(page, 'Move home').click()
    await button(asked, 'Move home').click()
    await expect(axis(page, 'x')).toHaveText('x 0.0')
    await stopped(page, service)
    await expect(page.locator('.control-tab .notice')).toHaveCount(0)
  })

  test('lists its keys in the ? dialog, and moves nothing while it is open', async ({
    page,
    service,
  }) => {
    await open(page, service)
    await page.keyboard.press('?')
    const dialog = page.getByRole('dialog', { name: 'Keyboard shortcuts' })
    await expect(dialog).toBeVisible()
    await expect(dialog).toMatchAriaSnapshot(`
      - heading "Stage" [level=3]
      - term: Up arrow
      - definition: Move up; hold to keep moving
      - term: Down arrow
      - definition: Move down; hold to keep moving
      - term: Left arrow
      - definition: Move left; hold to keep moving
      - term: Right arrow
      - definition: Move right; hold to keep moving
      - term: Page Up
      - definition: Focus up; hold to keep moving
      - term: Page Down
      - definition: Focus down; hold to keep moving
    `)
    await page.keyboard.press('ArrowRight')
    await page.keyboard.press('Escape')
    await expect(dialog).toBeHidden()
    // A tap now moves it: the one before, under the dialog, never did.
    await page.keyboard.press('ArrowLeft')
    await expect(axis(page, 'x')).toHaveText('x \u2212100.0')
  })
})

test.describe('the camera and capturing', () => {
  test('writes the exposure and the gain as they are typed, and says there is no light', async ({
    page,
    service,
  }) => {
    await open(page, service)
    const camera = part(page, 'Camera')
    const exposure = camera.getByLabel('Exposure', { exact: true })
    const gain = camera.getByLabel('Gain', { exact: true })
    await expect(exposure).toHaveValue('10')
    await expect(gain).toHaveValue('1')
    await exposure.fill('20')
    await exposure.press('Enter')
    await expect.poll(() => read(service, 'camera', 'exposure')).toBe(20)
    await gain.fill('2.5')
    await gain.press('Tab')
    await expect.poll(() => read(service, 'camera', 'gain')).toBe(2.5)
    await expect(part(page, 'Light')).toContainText('This microscope has no light to control.')
  })

  test('captures, and offers the picture it kept', async ({ page, service }) => {
    await open(page, service)
    const capture = part(page, 'Capture')
    await button(capture, 'Capture').click()
    const captured = capture.getByRole('status').filter({ hasText: 'Captured' })
    await expect(captured).toContainText('is kept in the Gallery.')
    const picture = captured.getByRole('link', { name: 'Picture (JPEG)' })
    await expect(picture).toHaveAttribute(
      'href',
      /\/api\/v1\/captures\/[0-9a-f-]{36}\/artifacts\/preview\.jpg$/,
    )
    const href = await picture.getAttribute('href')
    const served = await page.request.get(href ?? '')
    expect([served.status(), served.headers()['content-type']]).toEqual([200, 'image/jpeg'])
    await expect(button(capture, 'Capture')).toBeEnabled()
  })
})

for (const theme of ['light', 'dark'] as const) {
  test.describe(`in the ${theme} theme`, () => {
    test('the tab looks as its baselines, the live image masked, and axe finds nothing', async ({
      page,
      service,
    }) => {
      await open(page, service, theme)
      await expect(part(page, 'Camera').getByLabel('Exposure', { exact: true })).toHaveValue('10')
      await expect(part(page, 'Light')).toContainText('no light to control')
      await page.mouse.move(0, 0)
      const masked = { mask: [page.locator('.live-image')] }
      await expect(view(page)).toHaveScreenshot(`control-${theme}.png`, masked)
      await axe(page)
      // The pane's end: the light and the steps, below the camera.
      const pane = page.locator('.control-tab .pane')
      await pane.evaluate((element) => {
        const scrolled = element as unknown as { scrollTop: number; scrollHeight: number }
        scrolled.scrollTop = scrolled.scrollHeight
      })
      await expect(part(page, 'Steps')).toBeInViewport()
      await expect(view(page)).toHaveScreenshot(`control-end-${theme}.png`, masked)
    })

    test('its confirmation to move home looks as its baseline, and axe finds nothing', async ({
      page,
      service,
    }) => {
      await open(page, service, theme)
      await button(page, 'Move home').click()
      const asked = page.getByRole('dialog', { name: 'Move to (0, 0, 0)?' })
      await expect(button(asked, 'Move home')).toBeVisible()
      await page.mouse.move(0, 0)
      await expect(asked).toHaveScreenshot(`move-home-${theme}.png`, { stylePath: NO_LIVE_IMAGE })
      await axe(page, '[role="dialog"]')
    })

    test('a stage that can’t home: its alarm and its unlock look as their baselines, and axe finds nothing', async ({
      page,
      service,
    }) => {
      // The simulated stage homes: its capabilities read here as a stage's that doesn't.
      await page.route(`**${API_PREFIX}/stage/capabilities`, async (route) => {
        const served = await route.fetch()
        const capabilities = (await served.json()) as Record<string, unknown>
        await route.fulfill({ response: served, json: { ...capabilities, home: null } })
      })
      await open(page, service, theme)
      await hardLimit(service)
      const stage = part(page, 'Stage')
      const alarm = stage.locator('.notice.warning')
      await expect(alarm).toContainText('it can’t home', FIRST_LOAD)
      await expect(button(stage, 'Home the stage')).toHaveCount(0)
      await page.mouse.move(0, 0)
      await expect(alarm).toHaveScreenshot(`unlock-alarm-${theme}.png`)
      await axe(page)
      await button(alarm, 'Unlock the stage').click()
      const asked = page.getByRole('dialog', { name: 'Unlock the stage?' })
      await expect(asked).toContainText('the position it shows may be off')
      await expect(button(asked, 'Unlock')).toBeVisible()
      await page.mouse.move(0, 0)
      await expect(asked).toHaveScreenshot(`unlock-${theme}.png`, { stylePath: NO_LIVE_IMAGE })
      await axe(page, '[role="dialog"]')
      // Confirmed, it runs the stage's `home`, which ends the alarm.
      await button(asked, 'Unlock').click()
      await expect(asked).toBeHidden()
      await expect(alarm).toBeHidden(FIRST_LOAD)
      await expect.poll(() => read(service, 'stage', 'state')).toBe('idle')
    })
  })
}
