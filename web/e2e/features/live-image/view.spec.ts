// The View tab in a browser (P1.20), after microscope's `web/tests/e2e/view.spec.ts`, against a
// fixture stream (service.ts): the preview's frames drawn over the whole tab, the frame rate in a
// corner; the image fitted or filling the window, the choice kept between visits; the stream
// turned off, let go and kept off, then turned on from the image; a flash at the capture's event,
// held where the reader asks for less motion and faded where not; the stream let go while another
// tab is shown; and the WebSocket's viewport asked for, each frame acknowledged once drawn, and
// the viewport asked again as the window changes. Then the tab's baselines, fitted, filled,
// flashing and turned off, in both themes, on a paused clock so that the frame rate is the same
// each time, with axe finding nothing in each.
import AxeBuilder from '@axe-core/playwright'
import type { Page, WebSocketRoute } from '@playwright/test'
import { CAPTURED, SOCKET, expect, previewFrame, test } from './service.js'

/** How long a flash is drawn, ms: the live image's `FLASH_MS`. */
const FLASH_MS = 400

/** The step a viewport asked for is rounded up to: the live image's `VIEWPORT_STEP`. */
const VIEWPORT_STEP = 32

test.use({ viewport: { width: 1280, height: 800 } })

/** The View tab, in `theme` if one is given, once the connection has made contact. */
async function open(page: Page, theme?: 'light' | 'dark') {
  if (theme !== undefined) {
    await page.addInitScript(
      (kept) => localStorage.setItem('tetera.look', kept),
      JSON.stringify({ theme, accent: 'magenta' }),
    )
  }
  await page.goto('/#/view')
  await expect(page.getByRole('main', { name: 'View' })).toBeVisible()
  await contacted(page)
}

/** Waits until the page's connection has made contact, as e2e/app/shell.spec.ts does. */
async function contacted(page: Page) {
  await expect
    .poll(() =>
      page.evaluate("import('/src/api/store.ts').then((m) => m.useConnectionStore().state)"),
    )
    .toBe('connected')
}

/**
 * The page's clock, paused from before the app starts, as e2e/app/shell.spec.ts pauses it: the
 * frames' times and the flash's run on it only as the test runs it on.
 */
async function pauseClock(page: Page) {
  const now = Date.now()
  await page.clock.install({ time: now })
  await page.clock.pauseAt(now + 1_000)
}

/** The fixture stream's slide: a JPEG of `width` × `height`, drawn in the page. */
async function slide(page: Page, width = 640, height = 480): Promise<Buffer> {
  const base64 = await page.evaluate<string>(
    `import('/src/features/live-image/e2e.ts').then((m) => m.drawJpeg(${width}, ${height}))`,
  )
  return Buffer.from(base64, 'base64')
}

const image = (page: Page) => page.locator('.live-image')
const canvas = (page: Page) => page.getByRole('img', { name: 'The live image' })
const said = (page: Page) => image(page).getByRole('status')
const flash = (page: Page) => image(page).locator('[data-flash]')
const tool = (page: Page, name: string) => page.getByRole('button', { name, exact: true })
const tab = (page: Page, name: string) =>
  page.getByRole('navigation', { name: 'Tabs' }).getByRole('link', { name, exact: true })

/** `n` frames drawn, as the canvas counts them. */
async function shows(page: Page, n: number) {
  await expect(canvas(page)).toHaveAttribute('data-frames', String(n))
}

/** The pointer moved off the tools, to a corner of the image where nothing is drawn over it. */
async function away(page: Page) {
  const box = await image(page).boundingBox()
  if (box === null) throw new Error('the live image isn’t shown')
  await page.mouse.move(box.x + box.width - 8, box.y + box.height - 8)
}

/**
 * What axe finds on the page. In `legacy` mode axe runs in the page alone, rather than finishing
 * in a blank page of its own: as e2e/app/shell.spec.ts's `axe`.
 */
async function axe(page: Page, legacy = false) {
  const results = await new AxeBuilder({ page }).setLegacyMode(legacy).analyze()
  expect(
    results.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target).join(', ')}`),
  ).toEqual([])
}

/**
 * What axe finds while the page's clock is paused, as e2e/app/shell.spec.ts's `axeOnPausedClock`:
 * axe waits on timers of its own, so the clock is run on a millisecond at a time while it works,
 * in legacy mode, as a blank page of axe's own closing while the clock ran failed the test.
 */
async function axeOnPausedClock(page: Page) {
  let done = false
  const found = axe(page, true).finally(() => (done = true))
  while (!done) await page.clock.runFor(1)
  await found
}

test.describe('the View tab', () => {
  test('shows the fixture stream over the whole tab, its frame rate in a corner', async ({
    page,
    stub,
  }) => {
    await open(page)
    const jpeg = await slide(page)
    await expect.poll(() => stub.watching()).toBe(1)
    expect(stub.watching('lores_mjpeg_stream'), 'the full stream, not the small').toBe(0)
    await expect(image(page)).toHaveAttribute('data-source', 'mjpeg')
    stub.frame(jpeg)
    await shows(page, 1)
    await expect(said(page)).toHaveCount(0)
    await expect(canvas(page)).toHaveJSProperty('width', 640)
    await expect(canvas(page)).toHaveJSProperty('height', 480)
    for (let n = 2; n <= 5; n += 1) {
      stub.frame()
      await shows(page, n)
    }
    await expect(image(page).locator('.rate')).toHaveText(/^Frame rate: \d+(\.\d)? fps$/)
    expect(await image(page).boundingBox()).toEqual(await page.locator('main .view').boundingBox())
  })

  test('fits the image in the window or fills the window with it, and keeps the choice', async ({
    page,
    stub,
  }) => {
    await open(page)
    stub.frame(await slide(page))
    await shows(page, 1)
    await expect(canvas(page)).toHaveCSS('object-fit', 'contain')
    await tool(page, 'Fill the window with the image').click()
    await expect(canvas(page)).toHaveCSS('object-fit', 'cover')
    await page.reload()
    await contacted(page)
    await shows(page, 1)
    await expect(canvas(page)).toHaveCSS('object-fit', 'cover')
    await tool(page, 'Fit the image in the window').click()
    await expect(canvas(page)).toHaveCSS('object-fit', 'contain')
  })

  test('turns the stream off and lets it go, keeps it off, and turns it on from the image', async ({
    page,
    stub,
  }) => {
    await open(page)
    stub.frame(await slide(page))
    await shows(page, 1)
    await expect.poll(() => stub.following, 'the capture’s event followed').toBe(1)
    await tool(page, 'Turn the live image off').click()
    await expect(said(page)).toHaveText('The live image is turned off.')
    await expect(canvas(page)).toBeHidden()
    await expect.poll(() => stub.watching()).toBe(0)
    await expect.poll(() => stub.following).toBe(0)
    await page.reload()
    await contacted(page)
    await expect(said(page)).toHaveText('The live image is turned off.')
    await expect(tool(page, 'Turn the live image on')).toBeVisible()
    expect(stub.asked(), 'not asked for on the next visit').toBe(1)
    await image(page).getByRole('button', { name: 'Turn it on' }).click()
    await shows(page, 1)
    expect(stub.asked()).toBe(2)
    await expect(tool(page, 'Turn the live image off')).toBeVisible()
  })

  test('flashes at the capture’s event, held, fainter, where the reader asks for less motion', async ({
    page,
    stub,
  }) => {
    await pauseClock(page)
    await open(page)
    stub.frame(await slide(page))
    await shows(page, 1)
    await expect.poll(() => stub.following).toBe(1)
    await expect(flash(page)).toHaveCount(0)
    stub.send(CAPTURED, { id: 'capture-1' })
    await expect(flash(page)).toHaveCount(1)
    // playwright.config.ts asks for less motion: the flash isn't faded.
    await expect(flash(page)).toHaveCSS('opacity', '0.3')
    await page.clock.runFor(FLASH_MS)
    await expect(flash(page)).toHaveCount(0)
  })

  test('fades its flash where the reader doesn’t ask for less motion', async ({ page, stub }) => {
    await page.emulateMedia({ reducedMotion: 'no-preference' })
    await pauseClock(page)
    await open(page)
    stub.frame(await slide(page))
    await shows(page, 1)
    await expect.poll(() => stub.following).toBe(1)
    stub.send(CAPTURED)
    await expect(flash(page)).toHaveCount(1)
    await expect(flash(page)).toHaveCSS('animation-name', /^live-image-flash/)
    await expect(flash(page)).toHaveCSS('animation-duration', '0.2s')
    await page.clock.runFor(FLASH_MS)
    await expect(flash(page)).toHaveCount(0)
  })

  test('lets the stream go while another tab is shown, and watches it again on coming back', async ({
    page,
    stub,
  }) => {
    await open(page)
    stub.frame(await slide(page))
    await shows(page, 1)
    await tab(page, 'About').click()
    await expect(page.getByRole('main', { name: 'About' })).toBeVisible()
    await expect.poll(() => stub.watching()).toBe(0)
    await tab(page, 'View').click()
    await shows(page, 1)
    await expect.poll(() => stub.watching()).toBe(1)
    expect(stub.asked()).toBe(2)
  })
})

test.describe('the WebSocket', () => {
  test.use({ socket: true })

  test('asks for its viewport, acknowledges each frame once drawn, and asks again as the window changes', async ({
    page,
    stub,
  }) => {
    const sent: Record<string, unknown>[] = []
    let socket: WebSocketRoute | undefined
    await page.routeWebSocket(`**/api/v1/preview/${SOCKET}`, (ws) => {
      socket = ws
      ws.onMessage((message) => sent.push(JSON.parse(String(message)) as Record<string, unknown>))
    })
    const asked = async () => {
      const box = await image(page).boundingBox()
      if (box === null) throw new Error('the live image isn’t shown')
      const stepped = (length: number) => Math.ceil(length / VIEWPORT_STEP) * VIEWPORT_STEP
      return { width: stepped(box.width), height: stepped(box.height) }
    }
    await open(page)
    await expect(image(page)).toHaveAttribute('data-source', 'socket')
    const first = await asked()
    await expect.poll(() => sent.at(-1)).toEqual({ ...first, max_rate: 30 })
    expect(stub.asked(), 'no MJPEG stream as well').toBe(0)
    const jpeg = await slide(page)
    socket?.send(previewFrame(7, jpeg, 640, 480))
    await shows(page, 1)
    await expect.poll(() => sent.at(-1)).toEqual({ ...first, max_rate: 30, ack: 7 })
    socket?.send(previewFrame(8, jpeg, 640, 480))
    await shows(page, 2)
    await expect.poll(() => sent.at(-1)?.ack).toBe(8)
    await page.setViewportSize({ width: 1600, height: 1000 })
    await expect.poll(() => sent.at(-1)?.width).not.toBe(first.width)
    expect(sent.at(-1)).toEqual({ ...(await asked()), max_rate: 30, ack: 8 })
    await expect(said(page)).toHaveCount(0)
  })
})

for (const theme of ['light', 'dark'] as const) {
  test.describe(`in ${theme}`, () => {
    test('the tab looks as its baselines, fitted, filled, flashing and turned off, and axe finds nothing', async ({
      page,
      stub,
    }) => {
      await pauseClock(page)
      await open(page, theme)
      const jpeg = await slide(page)
      // Ten frames, 100 ms apart on the page's clock: 10 a second, each time.
      for (let n = 1; n <= 10; n += 1) {
        stub.frame(jpeg)
        await shows(page, n)
        await page.clock.runFor(100)
      }
      await expect(image(page).locator('.rate')).toHaveText('Frame rate: 10 fps')
      const view = page.locator('main .view')
      await expect(view).toHaveScreenshot(`fit-${theme}.png`)
      await axeOnPausedClock(page)

      await tool(page, 'Fill the window with the image').click()
      await away(page)
      await expect(canvas(page)).toHaveCSS('object-fit', 'cover')
      await expect(view).toHaveScreenshot(`fill-${theme}.png`)

      stub.send(CAPTURED)
      await expect(flash(page)).toHaveCount(1)
      await expect(view).toHaveScreenshot(`flash-${theme}.png`)
      await axeOnPausedClock(page)
      await page.clock.runFor(FLASH_MS)
      await expect(flash(page)).toHaveCount(0)

      await tool(page, 'Turn the live image off').click()
      await away(page)
      await expect(said(page)).toHaveText('The live image is turned off.')
      await expect(view).toHaveScreenshot(`off-${theme}.png`)
      await axeOnPausedClock(page)
    })
  })
}
