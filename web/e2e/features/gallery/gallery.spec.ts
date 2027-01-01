// The Gallery tab in a browser (P1.27), against the service: tetera-server with a data root of
// each test's own (e2e/api/service.ts, P1.10), so the gallery is P1.19's Thing over the store.
// The test kit seeds the data root (seed.ts) with twenty datasets of every kind (datasets.ts).
//
// An empty gallery says so, with the service's card types to filter by. A seeded one lists its
// datasets a page at a time, the newest first; filters them by type, and keeps the choice; shows
// each card's fields, state and thumbnail, and downloads its ZIP; deletes one dataset, the
// selected, and every dataset of the types shown, each once asked; reads the gallery again as the
// store changes; and views a burst's previews, zoomed and panned, and a stack's raw frames,
// drawn in the page, and played. Then its look in both themes, empty and seeded: the cards, the
// thumbnails with a selection, the viewer and a confirmation, with axe finding nothing in each.
import AxeBuilder from '@axe-core/playwright'
import type { Locator, Page } from '@playwright/test'
import { API_PREFIX, expect, test } from '../../api/service.js'
import { BURST, DATASETS, RESULT, SCAN, SLIDES, STACK } from './datasets.js'
import { seed } from './seed.js'

type Theme = 'light' | 'dark'

// The times on the cards in the reader's locale and zone: fixed, for the baselines.
test.use({ viewport: { width: 1280, height: 800 }, locale: 'en-GB', timezoneId: 'UTC' })

/** The Gallery tab, in `theme`, once its heading is shown. */
async function open(page: Page, theme: Theme = 'light') {
  await page.addInitScript(
    (kept) => localStorage.setItem('tetera.look', kept),
    JSON.stringify({ theme, accent: 'magenta' }),
  )
  await page.goto('/#/gallery')
  await expect(page.getByRole('heading', { level: 1, name: 'Gallery' })).toBeVisible()
}

/** What axe finds on the page, or only in `within`, for what hides the rest, as a dialog does. */
async function axe(page: Page, within?: string) {
  const builder = new AxeBuilder({ page })
  const results = await (within === undefined ? builder : builder.include(within)).analyze()
  expect(
    results.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target).join(', ')}`),
  ).toEqual([])
}

const view = (page: Page) => page.locator('main .view')
const types = (page: Page) => page.getByRole('group', { name: 'Card types' })
const cards = (page: Page) => page.getByRole('list', { name: 'Datasets' }).getByRole('article')
const card = (page: Page, name: string) => page.getByRole('article', { name, exact: true })
const showing = (page: Page) =>
  page
    .getByRole('main')
    .getByRole('status')
    .filter({ hasText: /^Showing/ })
const field = (of: Locator, label: string) => of.locator(`dt:text-is("${label}") + dd`)
const tool = (within: Page | Locator, name: string) =>
  within.getByRole('button', { name, exact: true })
const TITLES = ['Capture', 'Burst', 'Z-stack', 'Scan', 'Sequence', 'Result', 'Stitched image']

/** The pointer moved off the page's tools, and their tooltips gone. */
async function away(page: Page) {
  await page.mouse.move(0, 0)
  await expect(page.getByRole('tooltip')).toHaveCount(0)
}

/** Every thumbnail on screen loaded. */
async function thumbnailsShown(page: Page) {
  await expect
    .poll(() =>
      page.evaluate(
        `Array.from(document.querySelectorAll('.grid img'))
          .filter((i) => i.getBoundingClientRect().top < innerHeight)
          .every((i) => i.complete && i.naturalWidth > 0)`,
      ),
    )
    .toBe(true)
}

/** `picture`, an image, loaded, `width` pixels across. */
async function loaded(picture: Locator, width: number) {
  await expect(picture).toBeVisible()
  await expect
    .poll(() => picture.evaluate((i) => (i as unknown as { naturalWidth: number }).naturalWidth))
    .toBe(width)
}

/** What the viewer's canvas holds: its size, and whether every pixel is the same. */
function painted(page: Page) {
  return page.evaluate(`(() => {
    const canvas = document.querySelector('.viewer canvas')
    if (canvas === null) return null
    const { data } = canvas.getContext('2d').getImageData(0, 0, canvas.width, canvas.height)
    let [low, high] = [255, 0]
    for (let i = 0; i < data.length; i += 4) [low, high] = [Math.min(low, data[i]), Math.max(high, data[i])]
    return { width: canvas.width, height: canvas.height, blank: low === high }
  })()`)
}

test('says an empty gallery is empty, with the service’s card types to filter by', async ({
  page,
  service,
}) => {
  expect(service.running).toBe(true)
  await open(page)
  await expect(view(page).getByText('Nothing is here yet', { exact: false })).toBeVisible()
  await expect(types(page).getByRole('checkbox')).toHaveCount(TITLES.length)
  for (const title of TITLES) {
    await expect(types(page).getByRole('checkbox', { name: title })).toBeChecked()
  }
  await expect(tool(page, 'Delete all…')).toBeDisabled()
  await expect(tool(page, 'Select this page')).toHaveCount(0)
  // A type unticked is kept for the next visit.
  await types(page).getByRole('checkbox', { name: 'Scan' }).uncheck()
  await page.reload()
  await expect(types(page).getByRole('checkbox', { name: 'Scan' })).not.toBeChecked()
  await expect(types(page).getByRole('checkbox', { name: 'Capture' })).toBeChecked()
})

test.describe('a seeded gallery', () => {
  test.beforeEach(async ({ service }) => {
    await seed(service, DATASETS)
  })

  test('lists its datasets, the newest first, a page at a time, as many to a page as asked', async ({
    page,
  }) => {
    await open(page)
    await expect(cards(page)).toHaveCount(18)
    await expect(cards(page).first()).toHaveAccessibleName(RESULT)
    await expect(showing(page)).toHaveText('Showing 1–18 of 20')
    const pages = page.getByRole('navigation', { name: 'Pages' })
    await expect(tool(pages, 'Page 1')).toHaveAttribute('aria-current', 'page')
    await tool(pages, 'Page 2').click()
    await expect(showing(page)).toHaveText('Showing 19–20 of 20')
    await expect(cards(page)).toHaveCount(2)
    await expect(cards(page).first()).toHaveAccessibleName(SLIDES[1])
    await expect(cards(page).last()).toHaveAccessibleName(SLIDES[0])
    await tool(pages, 'The page before').click()
    await expect(showing(page)).toHaveText('Showing 1–18 of 20')
    // As many to a page as asked, kept for the next visit.
    await page.getByRole('combobox', { name: 'Cards to a page' }).click()
    await page.getByRole('option', { name: '25' }).click()
    await expect(cards(page)).toHaveCount(20)
    await expect(pages).toHaveCount(0)
    await page.reload()
    await expect(cards(page)).toHaveCount(20)
  })

  test('filters the cards by type, and keeps the choice for the next visit', async ({ page }) => {
    await open(page)
    await types(page).getByRole('checkbox', { name: 'Capture' }).uncheck()
    await expect(showing(page)).toHaveText('Showing 1–5 of 5')
    await expect(cards(page)).toHaveCount(5)
    await page.reload()
    await expect(types(page).getByRole('checkbox', { name: 'Capture' })).not.toBeChecked()
    await expect(cards(page)).toHaveCount(5)
    for (const title of TITLES.slice(1)) {
      await types(page).getByRole('checkbox', { name: title }).uncheck()
    }
    await expect(view(page).getByText('No card type is shown.', { exact: false })).toBeVisible()
    await expect(cards(page)).toHaveCount(0)
    await types(page).getByRole('checkbox', { name: 'Z-stack' }).check()
    await expect(cards(page)).toHaveCount(1)
    await expect(cards(page).first()).toHaveAccessibleName(STACK)
  })

  test('shows each card’s type, fields, state and thumbnail, and downloads its ZIP', async ({
    page,
  }) => {
    await open(page)
    const scan = card(page, SCAN)
    await expect(scan.getByText('Incomplete (the stage stopped): 4 of 9 frames.')).toBeVisible()
    await expect(field(scan, 'Frames')).toHaveText('4 of 9')
    await expect(field(scan, 'Taken')).toHaveText('22 Dec 2026, 10:15:00')
    await expect(field(scan, 'Duration')).toHaveText('42 s')
    const burst = card(page, BURST)
    await expect(burst.getByText('Burst', { exact: true })).toBeVisible()
    await expect(field(burst, 'Exposure')).toHaveText('10 ms')
    await loaded(tool(burst, `View ${BURST}`).locator('img'), 160)
    // A result with no frames has no thumbnail and nothing to view: its type's symbol.
    const result = card(page, RESULT)
    await expect(result.locator('img')).toHaveCount(0)
    await expect(tool(result, `View ${RESULT}`)).toHaveCount(0)
    await expect(field(result, 'Made by')).toHaveText('count_cells')
    // Its ZIP, as the service serves it.
    const slide = card(page, SLIDES[14])
    const downloading = page.waitForEvent('download')
    await slide.getByRole('link', { name: 'Everything (ZIP)' }).click()
    const download = await downloading
    expect(download.suggestedFilename()).toMatch(/\.zip$/)
    expect(await download.failure()).toBeNull()
  })

  test('deletes one dataset, then those selected, each once asked', async ({ page }) => {
    await open(page)
    await tool(card(page, SLIDES[14]), `Delete ${SLIDES[14]}`).click()
    const one = page.getByRole('dialog', { name: `Delete ${SLIDES[14]}` })
    await expect(one).toContainText('It can’t be got back.')
    await axe(page, '[role="dialog"]')
    await tool(one, 'Delete').click()
    await expect(card(page, SLIDES[14])).toHaveCount(0)
    await expect(showing(page)).toHaveText('Showing 1–18 of 19')
    // Two selected, and deleted together.
    for (const name of [SLIDES[13], SLIDES[12]]) {
      await card(page, name)
        .getByRole('checkbox', { name: `Select ${name}` })
        .check()
    }
    await expect(page.getByText('2 selected', { exact: true })).toBeVisible()
    await tool(page, 'Delete').click()
    const selected = page.getByRole('dialog', { name: 'Delete 2 datasets' })
    await expect(selected).toBeVisible()
    await axe(page, '[role="dialog"]')
    await tool(selected, 'Delete').click()
    await expect(showing(page)).toHaveText('Showing 1–17 of 17')
    await expect(card(page, SLIDES[13])).toHaveCount(0)
    await expect(card(page, SLIDES[12])).toHaveCount(0)
    await expect(page.getByText('2 selected', { exact: true })).toHaveCount(0)
    // Asked, and cancelled: nothing goes.
    await tool(card(page, SLIDES[11]), `Delete ${SLIDES[11]}`).click()
    await tool(page.getByRole('dialog', { name: `Delete ${SLIDES[11]}` }), 'Cancel').click()
    await expect(card(page, SLIDES[11])).toBeVisible()
    await expect(showing(page)).toHaveText('Showing 1–17 of 17')
  })

  test('deletes every dataset of the types shown, once asked', async ({ page }) => {
    await open(page)
    await types(page).getByRole('checkbox', { name: 'Capture' }).uncheck()
    await expect(showing(page)).toHaveText('Showing 1–5 of 5')
    await tool(page, 'Delete all…').click()
    const asked = page.getByRole('dialog', { name: 'Delete all' })
    await expect(asked.getByRole('listitem')).toHaveText(TITLES.slice(1))
    await expect(asked).toContainText('5 in all')
    await axe(page, '[role="dialog"]')
    await tool(asked, 'Delete all').click()
    await expect(view(page).getByText('No dataset of the types shown is here.')).toBeVisible()
    await types(page).getByRole('checkbox', { name: 'Capture' }).check()
    await expect(showing(page)).toHaveText('Showing 1–15 of 15')
  })

  test('reads the gallery again as the store changes', async ({ page, service, request }) => {
    await open(page)
    const zip = card(page, SLIDES[14]).getByRole('link', { name: 'Everything (ZIP)' })
    const id = /captures\/([^/]+)\/zip/.exec((await zip.getAttribute('href')) ?? '')?.[1]
    expect(id).toBeDefined()
    // Deleted by another client, straight from the service.
    const deleted = await request.delete(`${service.url}${API_PREFIX}/captures/${id}`)
    expect(deleted.status()).toBe(204)
    await expect(card(page, SLIDES[14])).toHaveCount(0)
    await expect(showing(page)).toHaveText('Showing 1–18 of 19')
  })

  test('views a burst’s previews, zoomed and panned, and closes, giving the focus back', async ({
    page,
  }) => {
    await open(page)
    const opener = tool(page, `View ${BURST}`)
    await opener.click()
    const viewer = page.getByRole('dialog', { name: BURST })
    await loaded(viewer.getByRole('img', { name: `${BURST}, frame 1 of 5` }), 320)
    await expect(viewer.getByText('Frame 1 of 5', { exact: true })).toBeVisible()
    const scale = viewer.locator('.scale')
    const fitted = (await scale.textContent()) ?? ''
    await tool(viewer, 'Zoom in').click()
    await expect(scale).not.toHaveText(fitted)
    // Dragged, the picture moves with the pointer.
    const layer = viewer.locator('.layer')
    const before = (await layer.getAttribute('style')) ?? ''
    const box = await viewer.locator('.surface').boundingBox()
    if (box === null) throw new Error('the viewer’s surface isn’t shown')
    const [x, y] = [box.x + box.width / 2, box.y + box.height / 2]
    await page.mouse.move(x, y)
    await page.mouse.down()
    await page.mouse.move(x - 120, y - 60, { steps: 4 })
    await page.mouse.up()
    await expect(layer).not.toHaveAttribute('style', before)
    await tool(viewer, 'Show all of it').click()
    await expect(scale).toHaveText(fitted)
    // The next frame, by its key.
    await page.keyboard.press('.')
    await loaded(viewer.getByRole('img', { name: `${BURST}, frame 2 of 5` }), 320)
    await page.keyboard.press('Escape')
    await expect(viewer).toHaveCount(0)
    await expect(opener).toBeFocused()
  })

  test('draws a stack’s raw frames in the page, and plays them', async ({ page }) => {
    await open(page)
    await tool(page, `View ${STACK}`).click()
    const viewer = page.getByRole('dialog', { name: STACK })
    await expect(viewer.getByRole('img', { name: `${STACK}, frame 1 of 6` })).toBeVisible()
    // Its raw Bayer pixels, as the service gives them, drawn: no preview, and not a blank.
    await expect(viewer.locator('img')).toHaveCount(0)
    await expect.poll(() => painted(page)).toEqual({ width: 256, height: 192, blank: false })
    // Each frame shown for 2 s. At the default half second, a machine under load could check for
    // frame 3 before it came and again after it went, and playing stops at the last frame
    // (P1.27's notes, "Under load").
    const each = viewer.getByRole('spinbutton', { name: 'Each for' })
    await each.fill('2')
    await each.press('Enter')
    await expect(each).toHaveAttribute('aria-valuenow', '2')
    await tool(viewer, 'Play the frames').click()
    await expect(viewer.getByText('Frame 3 of 6', { exact: true })).toBeVisible({ timeout: 15_000 })
    await tool(viewer, 'Pause').click()
    await expect(tool(viewer, 'Play the frames')).toBeVisible()
    await tool(viewer, 'Close the viewer').click()
    await expect(viewer).toHaveCount(0)
  })
})

for (const theme of ['light', 'dark'] as const) {
  test.describe(`in ${theme}`, () => {
    test('the empty tab looks as its baselines, its sidebar shown and hidden, and axe finds nothing', async ({
      page,
      service,
    }) => {
      expect(service.running).toBe(true)
      await open(page, theme)
      await expect(view(page).getByText('Nothing is here yet', { exact: false })).toBeVisible()
      await away(page)
      await expect(view(page)).toHaveScreenshot(`empty-${theme}.png`)
      await axe(page)
      await tool(page, 'Hide the sidebar').click()
      await expect(page.getByRole('region', { name: 'Show' })).toBeHidden()
      await away(page)
      await expect(view(page)).toHaveScreenshot(`no-sidebar-${theme}.png`)
      await axe(page)
    })

    test('the seeded tab, its thumbnails, the viewer and a confirmation look as their baselines, and axe finds nothing', async ({
      page,
      service,
    }) => {
      // It seeds 18 datasets and checks four looks with axe: about 8 s alone, but past a test's
      // 30 s while sessions build beside it (P1.27's notes, "Under load").
      test.slow()
      await seed(service, DATASETS)
      await open(page, theme)
      await expect(cards(page)).toHaveCount(18)
      await thumbnailsShown(page)
      await away(page)
      await expect(view(page)).toHaveScreenshot(`cards-${theme}.png`)
      await axe(page)
      // Thumbnails only, two selected.
      await tool(page, 'Show thumbnails only').click()
      for (const name of [BURST, SLIDES[14]]) {
        await card(page, name)
          .getByRole('checkbox', { name: `Select ${name}` })
          .check()
      }
      await thumbnailsShown(page)
      await away(page)
      await expect(view(page)).toHaveScreenshot(`thumbnails-${theme}.png`)
      await axe(page)
      // The viewer, over the tab.
      await tool(page, `View ${BURST}`).click()
      const viewer = page.getByRole('dialog', { name: BURST })
      await loaded(viewer.getByRole('img', { name: `${BURST}, frame 1 of 5` }), 320)
      await away(page)
      await expect(view(page)).toHaveScreenshot(`viewer-${theme}.png`)
      await axe(page)
      await page.keyboard.press('Escape')
      await expect(viewer).toHaveCount(0)
      // A confirmation.
      await tool(page, 'Delete all…').click()
      const asked = page.getByRole('dialog', { name: 'Delete all' })
      await expect(asked).toBeVisible()
      await away(page)
      await expect(asked).toHaveScreenshot(`delete-all-${theme}.png`)
      await axe(page, '[role="dialog"]')
    })
  })
}
