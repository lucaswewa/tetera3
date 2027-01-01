// The Slide Scan tab (P4.07), against the service: tetera-server with the simulated stage, camera
// and light (e2e/api/service.ts), through the dev server, after microscope's
// `web/tests/e2e/scan.spec.ts`. The camera–stage mapping and the background are kept in its data
// root as runs on the simulator wrote them, and its slide is tissue, as the plan's calibrated
// server is (m4.md, "The servers the tests start"; seed.ts).
//
// A 2 × 2 snake, chosen and set up by pointer, otherwise on the workflow's defaults, a smart stack
// at each site: the live image until its mosaic has a frame, then the mosaic growing, outlined,
// as the scan goes; its end stitched, with its stitched image, the scan in the Gallery and its
// ZIP. One chosen, set up and started by keyboard, its end stitched, its stitched image opened by
// keyboard; then another started by keyboard, cancelled after its first image: Cancel keeps the
// focus and says it is cancelling until the scan has stopped, the stage goes back, and the scan
// keeps what it took. And one started through the API, as a script would, on the workflow's
// defaults: picked up as the tab opens, and a Z-stack, which has no mosaic, as the service's status lists it while the tab
// shows its form. Each wait is for what the page shows, or for what the service says, never for a
// time: a bound is where a test fails rather than hangs.
import type { Locator, Page } from '@playwright/test'
import { expect, test } from '../../api/service.js'
import { OWNERS, calibrate, kept, tissue, written } from './seed.js'
import {
  DEVICES,
  begin,
  button,
  choose,
  chooseByKeyboard,
  datasetOf,
  doing,
  enter,
  fact,
  field,
  free,
  liveImage,
  link,
  log,
  mosaic,
  open,
  part,
  position,
  reread,
  said,
  start,
  status,
  workflow,
} from './tab.js'

test.use({
  viewport: { width: 1280, height: 800 },
  locale: 'en-GB',
  timezoneId: 'UTC',
  serviceDevices: DEVICES,
  // A click on what never shows fails within a minute, rather than at the test's bound.
  actionTimeout: 60_000,
})

/**
 * How long a 2 × 2 snake may take, at most, with its stitching: a bound of failure, not a
 * measure. A smart stack climbs through z at each site, a frame at a time, and the server renders
 * each on the CPU, a second or more on a machine that builds while it tests.
 */
const RUNNING = { timeout: 600_000 }

/** How long a test that runs a scan may take, the run and the rest. */
const RUN = 900_000

/** How long a site's image, or a cancel, may take, at most: a bound of failure. */
const SITE = { timeout: 180_000 }

/** What the mosaic's caption says it holds. */
const drawn = (page: Page) => mosaic(page).locator('figcaption .drawn')

/** The page's own, as far as these tests read it in the page. */
interface InPage {
  focused: string[]
  readonly document: {
    readonly activeElement: { readonly textContent: string | null } | null
    readonly body: unknown
    addEventListener(type: 'focusin', seen: () => void, capture: boolean): void
  }
  readonly MutationObserver: new (seen: () => void) => {
    observe(target: unknown, options: Readonly<Record<string, boolean>>): void
  }
}

/**
 * The words of the element that has the focus, now, then each time the page changes or the focus
 * moves, recorded in the page from now on: what held it through a change too quick to be waited
 * for. The focus is on no element for a moment as a part goes, until the new part's heading takes
 * it.
 */
async function recordFocus(page: Page) {
  await page.evaluate(() => {
    const inPage = globalThis as unknown as InPage
    const seen: string[] = []
    inPage.focused = seen
    const record = () => {
      const active = inPage.document.activeElement
      if (active === null || active === inPage.document.body) return
      const words = active.textContent?.replace(/\s+/g, ' ').trim() ?? ''
      if (seen.at(-1) !== words) seen.push(words)
    }
    record()
    new inPage.MutationObserver(record).observe(inPage.document.body, {
      subtree: true,
      childList: true,
      characterData: true,
    })
    inPage.document.addEventListener('focusin', record, true)
  })
}

/** The words of what held the focus, in turn, since `recordFocus`. */
const focused = (page: Page) => page.evaluate(() => (globalThis as unknown as InPage).focused)

const gallery = (page: Page, name: string) =>
  page.getByRole('list', { name: 'Datasets' }).getByRole('article', { name, exact: true })

/** Tab pressed until `wanted` has the focus, as a reader goes: a few presses at most. */
async function tabTo(page: Page, wanted: Locator) {
  for (let pressed = 0; pressed < 20; pressed += 1) {
    const inPage = (one: unknown) =>
      one === (globalThis as unknown as InPage).document.activeElement
    if (await wanted.evaluate(inPage)) return
    await page.keyboard.press('Tab')
  }
  await expect(wanted).toBeFocused()
}

test('a 2 × 2 snake runs from the tab by pointer, its mosaic growing, and ends stitched', async ({
  page,
  service,
}) => {
  test.setTimeout(RUN)
  await calibrate(service, ['mapping', 'background'])
  await tissue(service)
  // The mapping the scan finds its fields by is the record a run of the mapping wrote.
  expect(await kept(service, OWNERS.mapping)).toEqual(await written('mapping'))
  await open(page, service)
  // The histo scan, first chosen; the snake chosen instead, with its own settings.
  await expect(workflow(page)).toHaveText('Histo scan')
  await choose(page, 'Snake scan')
  await expect(part(page, 'New scan')).toContainText('each row the other way from the last')
  await enter(field(page, 'Columns'), '2')
  await enter(field(page, 'Rows'), '2')
  await expect(page.getByRole('switch', { name: 'Stitch automatically' })).toBeChecked()
  await button(part(page, 'New scan'), 'More').click()
  await field(page, 'Name').fill('e2e-snake')
  await free(service)
  await start(page).click()
  const scanning = part(page, 'Scanning')
  await expect(scanning).toBeVisible()
  await expect(scanning.getByRole('heading', { name: 'Scanning' })).toBeFocused()
  await expect(fact(page, 'workflow')).toHaveText('Snake scan')
  await expect(doing(page)).toContainText('Site 1 of 4', SITE)
  await expect(fact(page, 'taken')).toHaveText(/^\d of 4$/)
  // The live image until the mosaic has a frame, then the mosaic, growing, outlined.
  await expect(mosaic(page).getByRole('img', { name: /’s mosaic: \d images? drawn/ })).toBeVisible(
    SITE,
  )
  await expect(liveImage(page)).toHaveCount(0)
  await expect(fact(page, 'name')).toHaveText('e2e-snake')
  await expect(drawn(page)).toHaveText(/^[2-4] images drawn/, RUNNING)
  // Its end: stitched, as it says.
  const ended = part(page, 'Scan ended')
  await expect(ended).toBeVisible(RUNNING)
  await expect(ended.getByRole('heading', { name: 'Scan ended' })).toBeFocused()
  await expect(said(page)).toContainText('The scan is done')
  await expect(said(page)).toContainText(
    /Scanned 4 sites, taking 4 images in [0-9.]+ s: every site was visited; stitched\./,
  )
  await expect(ended.locator('[data-stitching]')).toHaveText(
    /^Stitched 4 tiles into \d+ × \d+ pixels, \d+ pyramid tiles: /,
  )
  await expect(fact(page, 'taken')).toHaveText('4 of 4')
  await expect(fact(page, 'sites')).toHaveText('4')
  await expect(fact(page, 'ran')).toHaveText(/^0:0\d:\d\d$/)
  await expect(drawn(page)).toHaveText('4 images drawn: the scan has finished')
  await expect(mosaic(page).locator('[data-outlines] rect')).toHaveCount(4)
  // Its log: the workflow's own lines without the names the server's log gives them.
  await expect(log(page)).toContainText('Began snake scan: a 2 × 2 snake, a smart stack at each')
  await expect(log(page)).toContainText('The scan was stitched: Stitched 4 tiles')
  await expect(log(page)).not.toContainText('workflow=')
  // Its ZIP.
  const downloading = page.waitForEvent('download', { timeout: 60_000 })
  await link(ended, 'Download its ZIP').click()
  const download = await downloading
  expect(download.suggestedFilename()).toMatch(/\.zip$/)
  expect(await download.failure()).toBeNull()
  // The scan and its stitched image, each at its own address in the Gallery, where the stitched
  // image's viewer opens it (P4.09); the stitched image's followed.
  const dataset = await datasetOf(page)
  const stitched = await datasetOf(page, 'Open the stitched image')
  expect(stitched).not.toBe(dataset)
  await link(ended, 'Open the stitched image').click()
  await expect(page).toHaveURL(new RegExp(`#/gallery/${stitched}$`))
  await expect(page.getByRole('heading', { level: 1, name: 'Gallery' })).toBeVisible()
  // The scan in the Gallery, with its four images.
  await expect(gallery(page, 'e2e-snake')).toBeVisible()
  await expect(gallery(page, 'e2e-snake')).toContainText('4 of 4')
  // Back on the tab, nothing runs: its form, for another, the end not shown again once left.
  await page.goBack()
  await expect(part(page, 'New scan')).toBeVisible()
  await expect(start(page)).toBeEnabled()
})

test('a snake set up and started by keyboard ends stitched, viewed by keyboard; another is cancelled, and the stage goes back', async ({
  page,
  service,
}) => {
  test.setTimeout(RUN)
  await calibrate(service, ['mapping', 'background'])
  await tissue(service)
  await open(page, service)
  // Chosen, set up and started from the keyboard, as a reader goes.
  await workflow(page).focus()
  await chooseByKeyboard(page, 'Snake scan')
  await page.keyboard.press('Tab')
  await expect(field(page, 'Columns')).toBeFocused()
  await page.keyboard.press('Control+A')
  await page.keyboard.type('2')
  await page.keyboard.press('Tab')
  await expect(field(page, 'Rows')).toBeFocused()
  await page.keyboard.press('Control+A')
  await page.keyboard.type('2')
  await tabTo(page, start(page))
  await free(service)
  await page.keyboard.press('Enter')
  const scanning = part(page, 'Scanning')
  await expect(scanning.getByRole('heading', { name: 'Scanning' })).toBeFocused()
  // Its mosaic growing, then its end, stitched, its heading taking the focus.
  await expect(drawn(page)).toHaveText(/^[2-4] images drawn/, RUNNING)
  const ended = part(page, 'Scan ended')
  await expect(ended.getByRole('heading', { name: 'Scan ended' })).toBeFocused(RUNNING)
  await expect(said(page)).toContainText(
    /Scanned 4 sites, taking 4 images in [0-9.]+ s: every site was visited; stitched\./,
  )
  await expect(drawn(page)).toHaveText('4 images drawn: the scan has finished')
  // Its stitched image, by keyboard, at its own address in the Gallery.
  const stitched = await datasetOf(page, 'Open the stitched image')
  await tabTo(page, link(ended, 'Open the stitched image'))
  await page.keyboard.press('Enter')
  await expect(page).toHaveURL(new RegExp(`#/gallery/${stitched}$`))
  await expect(page.getByRole('heading', { level: 1, name: 'Gallery' })).toBeVisible()
  // Back on the tab, its form, as it was set; another started from it, by keyboard.
  await page.goBack()
  await expect(field(page, 'Columns')).toHaveValue('2')
  await expect(field(page, 'Rows')).toHaveValue('2')
  await workflow(page).focus()
  await tabTo(page, start(page))
  await free(service)
  const began = await position(service)
  await page.keyboard.press('Enter')
  await expect(scanning.getByRole('heading', { name: 'Scanning' })).toBeFocused()
  await expect(fact(page, 'taken')).toHaveText(/^[1-3] of 4$/, SITE)
  // Cancelled, by keyboard: the button keeps the focus, saying so until the scan has stopped,
  // then its end's heading has it.
  await tabTo(page, button(scanning, 'Cancel'))
  await recordFocus(page)
  await page.keyboard.press('Enter')
  await expect(ended).toBeVisible(SITE)
  await expect(ended.getByRole('heading', { name: 'Scan ended' })).toBeFocused()
  expect(await focused(page)).toEqual(['Cancel', 'Cancelling…', 'Scan ended'])
  await expect(said(page)).toContainText('The scan was cancelled')
  await expect(said(page)).toContainText(
    /It kept [1-3] images?, from [1-3] sites?, in [0-9.]+ s\. The stage went back to where the scan began\./,
  )
  await expect(log(page)).toContainText('The stage is back where the scan began')
  await expect(log(page)).toContainText('was cancelled.')
  // Back where it began, as the service says.
  const at = await position(service)
  for (const axis of ['x', 'y', 'z'] as const) {
    expect(Math.abs(at[axis] - began[axis]), `${axis}: ${at[axis]} of ${began[axis]}`).toBeLessThan(
      0.5,
    )
  }
  // What it kept, in the Gallery, by keyboard.
  const dataset = await datasetOf(page)
  await tabTo(page, link(ended, 'Open the scan in the Gallery'))
  await page.keyboard.press('Enter')
  await expect(page).toHaveURL(new RegExp(`#/gallery/${dataset}$`))
  await expect(page.getByRole('heading', { level: 1, name: 'Gallery' })).toBeVisible()
})

test('a scan started through the API is picked up as the tab opens, and a Z-stack as the status lists it', async ({
  page,
  service,
}) => {
  test.setTimeout(RUN)
  await calibrate(service, ['mapping', 'background'])
  await tissue(service)
  // Begun before the tab opens: a snake on the workflow's defaults, 3 × 2, named.
  const first = await begin(service, 'snake_workflow', { name: 'e2e-script' })
  await page.addInitScript(() =>
    localStorage.setItem('tetera.look', JSON.stringify({ theme: 'light', accent: 'magenta' })),
  )
  await page.goto('/#/slide-scan')
  await expect(part(page, 'Scanning')).toBeVisible(SITE)
  await expect(fact(page, 'workflow')).toHaveText('Snake scan')
  await expect(fact(page, 'taken')).toHaveText(/ of 6$/, SITE)
  await expect(part(page, 'Scan ended')).toBeVisible(RUNNING)
  await expect(said(page)).toContainText('The scan is done')
  await expect(said(page)).toContainText(/Scanned 6 sites, taking 6 images in [0-9.]+ s/)
  await expect(fact(page, 'name')).toHaveText('e2e-script')
  expect((await reread(service, first)).status).toBe('completed')
  // Set up again, by keyboard, then a Z-stack begun while the form shows: the status lists its job.
  await button(page, 'Set up another scan').focus()
  await page.keyboard.press('Enter')
  await expect(part(page, 'New scan').getByRole('heading', { name: 'New scan' })).toBeFocused()
  await expect(start(page)).toBeEnabled()
  await free(service)
  const second = await begin(service, 'z_stack', {})
  await expect
    .poll(async () => (await status(service)).jobs.some((job) => job.kind === 'z_stack'), SITE)
    .toBe(true)
  await expect(part(page, 'Scanning')).toBeVisible(SITE)
  await expect(fact(page, 'workflow')).toHaveText('Z-stack')
  await expect(fact(page, 'taken')).toHaveText(/ of 9$/, SITE)
  // A stack has no mosaic: the live image, while it is taken.
  await expect(liveImage(page)).toBeVisible()
  await expect(mosaic(page)).toHaveCount(0)
  await expect(part(page, 'Scan ended')).toBeVisible(RUNNING)
  await expect(said(page)).toContainText(
    /Took a z-stack of 9 planes, 2 µm apart, from -8\.00 to 8\.00 µm\./,
  )
  await expect(mosaic(page)).toHaveCount(0)
  expect((await reread(service, second)).status).toBe('completed')
})
