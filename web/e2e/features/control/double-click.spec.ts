// Double-click to move on the Control tab (P3.10), against the service: tetera-server with the
// simulated stage, camera and light (e2e/api/service.ts), the camera turned and mirrored on its
// mount, through the dev server.
//
// A point double-clicked on the live image comes to the middle, within 2 % of the image's width,
// as the simulator's truth judges where it went: by the mapping the service measured, its record
// read as the service wrote it (ADR-0039, 8), and by one seeded as a run wrote it. Without a
// mapping, or with a stale one, the stage doesn't move, the tab says why and offers the wizard at
// its mapping task; that notice's look in both themes, and axe finding nothing. Each wait is for
// what the page shows, or for what the service says, never for a time: a bound is where a test
// fails rather than hangs.
import { writeFile } from 'node:fs/promises'
import type { Page } from '@playwright/test'
import { expect, test, type Service } from '../../api/service.js'
import { MAPPING, TURNED, begin, keep, kept, measured, over, reread, type Kept } from './seed.js'
import {
  DEVICES,
  NO_LIVE_IMAGE,
  axe,
  button,
  liveImage,
  open,
  position,
  read,
  streaming,
  type Theme,
} from './tab.js'

test.use({
  viewport: { width: 1280, height: 800 },
  locale: 'en-GB',
  timezoneId: 'UTC',
  serviceDevices: DEVICES,
})

/**
 * How long the mapping's run may take, at most: a bound of failure, not a measure. It takes some
 * sixty of the preview's frames, each after a move, and the server renders each on the CPU, a
 * second or more on a machine that builds while it tests.
 */
const MEASURING = { timeout: 600_000 }

/** How long a test that measures may take, the run and the rest. */
const RUN = 720_000

/** How long a move may take, at most: a bound of failure. */
const MOVING = { timeout: 60_000 }

type Matrix = [[number, number], [number, number]]
type Point = { x: number; y: number }

/**
 * Double-clicks the live image at `at`, shares of its frame from its middle, as P1.20's image is
 * fitted in its box.
 */
async function doubleClick(page: Page, at: Point) {
  const canvas = liveImage(page).locator('canvas')
  const { box, image } = await canvas.evaluate((element) => {
    // The page's canvas: its box, and its bitmap's size, the frame's.
    const drawn = element as unknown as {
      getBoundingClientRect(): { left: number; top: number; width: number; height: number }
      width: number
      height: number
    }
    const rect = drawn.getBoundingClientRect()
    return {
      box: { x: rect.left, y: rect.top, width: rect.width, height: rect.height },
      image: { width: drawn.width, height: drawn.height },
    }
  })
  const scale = Math.min(box.width / image.width, box.height / image.height)
  await page.mouse.dblclick(
    box.x + box.width / 2 + at.x * image.width * scale,
    box.y + box.height / 2 + at.y * image.height * scale,
  )
}

/** The frames' size the mapping was measured in, pixels, as its record says. */
function sizeOf(record: Kept): { width: number; height: number } {
  const setup = record.values.setup as { width: number; height: number }
  return { width: setup.width, height: setup.height }
}

/**
 * Double-clicks `at`, and how far from the frame's middle the point clicked is once the stage has
 * moved, pixels: the image moved by the simulator's true matrix's inverse times the stage's move.
 */
async function missedBy(
  page: Page,
  service: Service,
  at: Point,
  size: { width: number; height: number },
) {
  const truths = (await read(service, 'simulation', 'truths')) as { image_to_stage: Matrix }
  const [[a, b], [c, d]] = truths.image_to_stage
  const before = await position(service)
  await doubleClick(page, at)
  // Moved, and still.
  await expect
    .poll(async () => {
      const now = await position(service)
      return now.x !== before.x || now.y !== before.y
    }, MOVING)
    .toBe(true)
  await expect.poll(() => read(service, 'stage', 'state'), MOVING).toBe('idle')
  const after = await position(service)
  expect(after.z, 'a double-click moves only across').toBeCloseTo(before.z, 6)
  const [dx, dy] = [after.x - before.x, after.y - before.y]
  const det = a * d - b * c
  const moved = { x: (d * dx - b * dy) / det, y: (a * dy - c * dx) / det }
  const now = { x: at.x * size.width + moved.x, y: at.y * size.height + moved.y }
  return Math.hypot(now.x, now.y)
}

/** What the tab says over the image, after a double-click. */
const unmoved = (page: Page) => page.locator('.control-tab .image .notice')

/** What the calibration wizard is asked to show, as the app's own module says. */
async function wizardAsked(page: Page): Promise<unknown> {
  return page.evaluate(
    "import('/src/features/calibration-wizard/wizard.ts').then((wizard) => JSON.parse(JSON.stringify(wizard.useAsked().value ?? null)))",
  )
}

test.describe('a double-click on the live image', () => {
  test('brings the point to the middle by the mapping the service measured, as it wrote it', async ({
    page,
    service,
  }) => {
    test.setTimeout(RUN)
    await keep(service, [TURNED])
    await open(page, service)
    await streaming(page)
    // Measured, through its Thing, as the wizard runs it.
    let run = await begin(service, 'camera_stage_mapping', 'run', { settings: {} })
    await expect
      .poll(async () => {
        run = await reread(service, run)
        return over(run.status)
      }, MEASURING)
      .toBe(true)
    expect(run.status, JSON.stringify(run.error)).toBe('completed')
    const record = (await kept(service, MAPPING)) as Kept
    expect(record.version).toBe(1)
    // Kept beside the test's results, as the record a seed takes (mapping.json).
    const written = test.info().outputPath('mapping.json')
    await writeFile(written, `${JSON.stringify(record.values, null, 2)}\n`)
    await test.info().attach('mapping.json', { path: written, contentType: 'application/json' })
    // A fifth of the way across and a quarter down, as P3.02's kit test takes it.
    const size = sizeOf(record)
    const missed = await missedBy(page, service, { x: -0.3, y: -0.25 }, size)
    expect(missed, `${missed.toFixed(1)} pixels from the middle`).toBeLessThan(0.02 * size.width)
    await expect(unmoved(page)).toHaveCount(0)
  })

  test('brings the point to the middle by a mapping kept, wherever it is', async ({
    page,
    service,
  }) => {
    const record = await measured()
    await keep(service, [TURNED, record])
    await open(page, service)
    await streaming(page)
    const size = sizeOf(record)
    for (const at of [
      { x: 0.3, y: 0.2 },
      { x: -0.1, y: 0.35 },
    ]) {
      const missed = await missedBy(page, service, at, size)
      expect(missed, `${missed.toFixed(1)} pixels from the middle`).toBeLessThan(0.02 * size.width)
    }
    await expect(unmoved(page)).toHaveCount(0)
  })

  test('doesn’t move without a mapping: it says why, and offers the wizard at its mapping', async ({
    page,
    service,
  }) => {
    await open(page, service)
    await streaming(page)
    const before = await position(service)
    await doubleClick(page, { x: 0.3, y: 0.2 })
    const said = unmoved(page)
    await expect(said).toContainText('The camera–stage mapping isn’t measured')
    await expect(said).toContainText('Double-clicking the image moves the stage by it')
    expect(await position(service)).toEqual(before)
    expect(await wizardAsked(page)).toBeNull()
    await button(said, 'Measure the mapping').click()
    await expect(said).toHaveCount(0)
    expect(await wizardAsked(page)).toEqual({ tasks: ['mapping'] })
    expect(await read(service, 'stage', 'state')).toBe('idle')
    expect(await position(service)).toEqual(before)
  })

  test('doesn’t move by a stale mapping, saying why, and offers to measure it again', async ({
    page,
    service,
  }) => {
    const record = await measured()
    const setup = record.values.setup as Record<string, unknown>
    // Measured in another of the camera's modes than it is in.
    const stale = { ...record, values: { ...record.values, setup: { ...setup, mode: 7 } } }
    await keep(service, [TURNED, stale])
    await open(page, service)
    await streaming(page)
    const before = await position(service)
    await doubleClick(page, { x: -0.2, y: 0.1 })
    const said = unmoved(page)
    await expect(said).toContainText('The camera–stage mapping is stale')
    await expect(said).toContainText('It was measured in another of the camera’s modes.')
    expect(await position(service)).toEqual(before)
    // Dismissed by keyboard, it says nothing more, and offers nothing.
    await button(said, 'Dismiss: The camera–stage mapping is stale').focus()
    await page.keyboard.press('Enter')
    await expect(said).toHaveCount(0)
    expect(await wizardAsked(page)).toBeNull()
  })
})

for (const theme of ['light', 'dark'] as const satisfies readonly Theme[]) {
  test(`in the ${theme} theme, what a double-click without a mapping says looks as its baseline, and axe finds nothing`, async ({
    page,
    service,
  }) => {
    await open(page, service, theme)
    await streaming(page)
    await doubleClick(page, { x: 0.3, y: 0.2 })
    const said = unmoved(page)
    await expect(button(said, 'Measure the mapping')).toBeVisible()
    await page.mouse.move(0, 0)
    await expect(said).toHaveScreenshot(`unmoved-${theme}.png`, { stylePath: NO_LIVE_IMAGE })
    await axe(page)
  })
}
