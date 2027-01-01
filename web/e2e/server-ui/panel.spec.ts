// Server-described panels in a browser (P1.12): the fixture panel, which has every element of
// `tetera-ui-api`, drawn against the stub of the service; each field written, and its property
// seen written by the service; a refusal said; a condition kept up; a button's question and its
// progress dialog; and the page and both dialogs as their baselines, with axe finding nothing,
// in both themes, each taken while every stream shows its frame (P4.12). And a stream through
// the dev server breaks as its service stops, where it stayed open in silence (P4.12). Nothing
// here runs the page's clock: each test waits for what it expects.
import AxeBuilder from '@axe-core/playwright'
import type { Page, PageAssertionsToHaveScreenshotOptions } from '@playwright/test'
import { get, type IncomingMessage } from 'node:http'
import { expect, test, type Stub } from './stub.js'

/** What the fixture's page holds for a test (src/server-ui/e2e.ts). */
interface InPage {
  readonly serverUi: { drawJpeg(width: number, height: number): Promise<string> }
}

/** The kinds of element the fixture panel draws at first: all twelve. */
const KINDS = [
  ...['help', 'group', 'number', 'integer', 'slider', 'toggle', 'select', 'stream'],
  ...['text', 'progress', 'value', 'button'],
]

/** The fixture's page in `theme`, its panel drawn, its values read and the camera's frame shown. */
async function open(page: Page, stub: Stub, theme: 'light' | 'dark' = 'light') {
  await page.goto(`/e2e/server-ui/fixture.html?theme=${theme}`)
  await expect(page.getByRole('heading', { name: 'Server-described panels' })).toBeVisible()
  const jpeg = await page.evaluate(() =>
    (globalThis as unknown as InPage).serverUi.drawJpeg(160, 120),
  )
  stub.frame(Buffer.from(jpeg, 'base64'))
  await expect(page.locator('[data-kind="stream"] canvas')).toHaveAttribute('data-frames', /\d/)
  await expect(page.getByRole('spinbutton', { name: 'Exposure' })).toHaveValue('20')
  await expect(page.getByRole('textbox', { name: 'Notes' })).toHaveValue('Stained with eosin.')
  await expect(page.getByText('x: 1250, y: -300, z: 40')).toBeVisible()
  await expect(page.locator('[data-kind="stream"] .cover')).toHaveCount(0)
}

/** Each camera's stream on the page: the panel's, and a progress dialog's while one is open. */
const STREAMS = '.stream[data-status]'

/**
 * Waits until each stream on the page shows its frame. One watched again shows nothing until
 * the next frame comes, and the stub sends one only when told, where a camera sends the next at
 * once: so a stream that waits for one is sent its frame again.
 */
async function framed(page: Page, stub: Stub): Promise<void> {
  const streams = page.locator(STREAMS)
  await expect
    .poll(async () => {
      const shown = await streams.evaluateAll((all) => all.map((s) => s.dataset.status))
      if (shown.includes('connecting')) stub.frame()
      return shown.length > 0 && shown.every((status) => status === 'live')
    })
    .toBe(true)
}

/** A stream's element in the page, as far as a look reads it. */
interface StreamElement {
  readonly dataset: { readonly status?: string }
}

/** A watch on the page's elements: the page's own `MutationObserver`. */
interface Watch {
  observe(target: unknown, options: object): void
  disconnect(): void
}

/**
 * What the page holds, as far as a look reads it: its document, its watch and its events, named
 * here as this folder's TypeScript has no DOM, and what it keeps of its streams while a look is
 * taken.
 */
interface Watching {
  readonly document: {
    readonly body: unknown
    querySelectorAll(selector: string): Iterable<StreamElement>
    dispatchEvent(event: unknown): boolean
  }
  readonly MutationObserver: new (seen: () => void) => Watch
  readonly Event: new (type: string) => unknown
  left: boolean
  watching?: Watch
}

/** In the page: notes, from now on, a stream that stops showing its frame. */
function watchLeaves(selector: string): void {
  const at = globalThis as unknown as Watching
  at.watching?.disconnect()
  at.left = false
  const check = () => {
    const streams = [...at.document.querySelectorAll(selector)]
    if (streams.some((s) => s.dataset.status !== 'live')) at.left = true
  }
  at.watching = new at.MutationObserver(check)
  const watched = { subtree: true, childList: true, attributeFilter: ['data-status'] }
  at.watching.observe(at.document.body, watched)
  check()
}

/**
 * Takes the page's look `name` while each stream shows its frame (P4.12). On a laptop short of
 * memory, the connection's heartbeat can come late: the app reconnects, and each stream, left
 * and watched again, says "Connecting to the camera…" until its next frame, as P1.12's panel
 * once did in its look. So a look is taken once each stream shows its frame, and taken again
 * where one stopped showing it meanwhile; one that differs while each showed its frame
 * throughout differs.
 */
async function look(
  page: Page,
  stub: Stub,
  name: string,
  options?: PageAssertionsToHaveScreenshotOptions,
): Promise<void> {
  for (let taken = 1; ; taken += 1) {
    await framed(page, stub)
    await page.evaluate(watchLeaves, STREAMS)
    let differs: unknown
    try {
      await expect(page).toHaveScreenshot(name, options)
    } catch (error) {
      differs = error
    }
    const left = await page.evaluate(() => (globalThis as unknown as Watching).left)
    if (!left) {
      if (differs !== undefined) throw differs
      return
    }
    if (taken === 3) throw differs ?? new Error(`a stream stopped showing its frame in ${name}`)
  }
}

/** What axe finds on the page. */
async function axe(page: Page) {
  const results = await new AxeBuilder({ page }).analyze()
  expect(
    results.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target).join(', ')}`),
  ).toEqual([])
}

/** The stub's first run of `action`, once it has one. */
async function runOf(stub: Stub, action: string) {
  await expect.poll(() => stub.runs.some((run) => run.action === action)).toBe(true)
  return stub.runs.find((run) => run.action === action)!
}

for (const theme of ['light', 'dark'] as const) {
  test.describe(`in ${theme}`, () => {
    test('the fixture panel draws every element, looks as its baseline, and axe finds nothing', async ({
      page,
      stub,
    }) => {
      await open(page, stub, theme)
      for (const kind of KINDS) {
        await expect(page.locator(`[data-kind="${kind}"]`).first(), kind).toBeVisible()
      }
      await expect(page.locator('[data-broken]')).toHaveCount(2)
      await expect(page.getByText('This part of the panel, a “gauge”')).toBeVisible()
      await expect(page.getByRole('button', { name: 'Halt' })).toHaveCount(0)
      await look(page, stub, `panel-${theme}.png`, { fullPage: true })
      await axe(page)
    })

    test('a button asks its question, then shows its progress in a dialog, each as its baseline', async ({
      page,
      stub,
    }) => {
      await open(page, stub, theme)
      await page.getByRole('button', { name: 'Autofocus' }).click()
      const asking = page.getByRole('dialog', { name: 'Autofocus' })
      await expect(asking.getByText('Move the stage to focus?')).toBeVisible()
      await look(page, stub, `confirm-${theme}.png`)
      await axe(page)
      await asking.getByRole('button', { name: 'Autofocus' }).click()
      const run = await runOf(stub, 'autofocus')
      expect(run.input).toEqual({ range_um: 200 })
      run.log('Coarse focus: 120 µm')
      run.log('Fine focus: 4 µm')
      const watching = page.getByRole('dialog', { name: 'Autofocus' })
      await expect(watching.getByRole('log').getByRole('listitem')).toHaveCount(2)
      stub.frame()
      await expect(watching.locator('canvas')).toHaveAttribute('data-frames', /\d/)
      await expect(watching.locator('.cover')).toHaveCount(0)
      // The browser's own indeterminate bar moves, whatever the reader asks: it is left out.
      await look(page, stub, `progress-${theme}.png`, { mask: [watching.locator('progress')] })
      await axe(page)
      run.complete()
      await expect(watching).toBeHidden()
      await expect(page.getByRole('status').filter({ hasText: 'In focus.' })).toBeVisible()
    })
  })
}

test.describe('a field', () => {
  test('writes a number on Enter, and says why the service refuses one', async ({ page, stub }) => {
    await open(page, stub)
    const exposure = page.getByRole('spinbutton', { name: 'Exposure' })
    await exposure.fill('35')
    await exposure.press('Enter')
    await expect.poll(() => stub.writes('fixture', 'exposure_ms')).toEqual([35])
    stub.refuse('fixture', 'exposure_ms', 'at most 50 ms while it streams')
    await exposure.fill('60')
    await exposure.press('Enter')
    await expect(page.getByText('Couldn’t set it: at most 50 ms while it streams')).toBeVisible()
    await expect(exposure).toHaveValue('35')
    await expect(exposure).toHaveAttribute('aria-invalid', 'true')
    expect(stub.writes('fixture', 'exposure_ms')).toEqual([35, 60])
    expect(stub.value('fixture', 'exposure_ms')).toBe(35)
  })

  test('writes each kind of field, and the service has what was written', async ({
    page,
    stub,
  }) => {
    await open(page, stub)
    const frames = page.getByRole('spinbutton', { name: 'Frames' })
    await frames.fill('12')
    await frames.press('Tab')
    await page.getByRole('slider', { name: 'Gamma' }).press('ArrowRight')
    await page.getByRole('switch', { name: 'Reduce noise' }).click()
    await page.getByRole('combobox', { name: 'Mode' }).click()
    await page.getByRole('option', { name: 'Still' }).click()
    await page.getByRole('textbox', { name: 'Name' }).fill('Slide 2')
    const minutes = page.getByRole('group', { name: 'Interval' }).getByRole('spinbutton', {
      name: 'Minutes',
    })
    await minutes.fill('5')
    await minutes.press('Enter')
    await expect
      .poll(() =>
        ['frames', 'gamma', 'denoise', 'mode', 'dataset_name', 'interval_s'].map((property) =>
          stub.value('fixture', property),
        ),
      )
      .toEqual([12, 1.1, false, 'still', 'Slide 2', 3905])
    expect(stub.writes('fixture', 'dataset_name'), 'once typing had stopped').toEqual(['Slide 2'])
  })

  test('shows what the service tells, and an element whose condition comes to hold', async ({
    page,
    stub,
  }) => {
    await open(page, stub)
    stub.tell('fixture', 'mode', 'stack')
    await expect(page.getByRole('combobox', { name: 'Mode' })).toHaveText('Stack')
    stub.tell('stage', 'moving', true)
    await expect(page.getByRole('button', { name: 'Halt' })).toBeVisible()
    stub.tell('stage', 'moving', false)
    await expect(page.getByRole('button', { name: 'Halt' })).toHaveCount(0)
  })
})

test('a look is taken once each stream shows its frame again, where the app reconnected', async ({
  page,
  stub,
}) => {
  await open(page, stub)
  // As a late heartbeat leaves it: the stream left, and watched again within its linger, it
  // waits for a frame that the stub sends only when told.
  await page.evaluate(() => {
    const at = globalThis as unknown as Watching
    const shown = (state: 'hidden' | 'visible') => {
      Object.defineProperty(at.document, 'visibilityState', { value: state, configurable: true })
      at.document.dispatchEvent(new at.Event('visibilitychange'))
    }
    shown('hidden')
    shown('visible')
  })
  await expect(page.locator('[data-kind="stream"] .cover')).toHaveText('Connecting to the camera…')
  await look(page, stub, 'panel-light.png', { fullPage: true })
})

test('a stream through the dev server breaks as its service stops, where it stayed open', async ({
  baseURL,
  stub,
}) => {
  // Fetched from here, not by the page, whose client would reconnect: the cookie names the stub.
  const url = new URL('/api/v1/camera/lores_mjpeg_stream', baseURL)
  const answer = await new Promise<IncomingMessage>((resolve, reject) => {
    get(url, { headers: { cookie: `tetera-service=${stub.port}` } }, resolve).on('error', reject)
  })
  expect(answer.statusCode).toBe(200)
  expect(answer.headers['content-type']).toMatch(/^multipart\/x-mixed-replace/)
  const ended = new Promise<string>((resolve) => {
    answer.on('error', () => undefined)
    answer.on('close', () => resolve(answer.complete ? 'ended' : 'broken'))
  })
  answer.resume()
  await stub.stop()
  expect(await ended).toBe('broken')
})

test('a button says its output once its action has run', async ({ page, stub }) => {
  await open(page, stub)
  await page.getByRole('button', { name: 'Capture' }).click()
  const run = await runOf(stub, 'capture')
  expect(run.input).toEqual({ frames: 2 })
  await expect(page.getByRole('status').filter({ hasText: 'Running…' })).toBeVisible()
  run.complete({ message: 'Saved 2 frames.' })
  await expect(page.getByRole('status').filter({ hasText: 'Saved 2 frames.' })).toBeVisible()
})
