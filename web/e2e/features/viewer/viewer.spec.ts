// The Gallery's viewer in a browser (P4.09), after Tetera's test of its own, against the service:
// tetera-server with a data root of each test's own (e2e/api/service.ts, P1.10), seeded by the
// test kit (../gallery/seed.ts) with a scan, the stitched image of it and a sequence
// (datasets.ts).
//
// The stitched image in deep zoom, its tiles fetched through the app's client: zoomed to its
// pixels and back, by the keys and by the pointer; panned by a drag and by the arrows; its
// navigator showing where the view is, and moving it. Its looks changed and reset, on the picture
// alone, and full screen. The sequence stepped through and played, by the keys and the pointer,
// each frame's time from its record, the next two frames fetched ahead. The Gallery opened at
// `#/gallery/<dataset>`, and closing the viewer going back to `#/gallery`. A card's workflow
// action, Stitch again, run by the pointer and the keyboard, and what the service's job said of
// it read as the service wrote it. On a service that asks for its token, the tiles fetched with
// it. Then the looks in both themes, the stitched image and the
// sequence with looks changed, with axe finding nothing in each. Each wait is for what the page
// shows, or for what the service says, never for a time.
import AxeBuilder from '@axe-core/playwright'
import type { CDPSession, Locator, Page } from '@playwright/test'
import { expect, test } from '../../api/service.js'
import { seed } from '../gallery/seed.js'
import { DATASETS, EVERY, FRAMES, MOSAIC, SCAN, SEQUENCE, STITCHED } from './datasets.js'

type Theme = 'light' | 'dark'

test.use({ viewport: { width: 1280, height: 800 }, locale: 'en-GB', timezoneId: 'UTC' })

/**
 * The first wait after the page opens: the dev server may be transforming the tab's modules for
 * the first time, OpenSeadragon's among them, so it is never the tightest.
 */
const FIRST_LOAD = { timeout: 30_000 }

/** Where the app keeps the token in the browser: the API's `TOKEN_KEY`. */
const TOKEN_KEY = 'tetera.token'

/** The Gallery at `#/<route>`, in `theme`, once its heading is shown. */
async function open(page: Page, theme: Theme = 'light', route = 'gallery') {
  await page.addInitScript(
    (look) => localStorage.setItem('tetera.look', look),
    JSON.stringify({ theme, accent: 'magenta' }),
  )
  await page.goto(`/#/${route}`)
  await expect(page.getByRole('heading', { level: 1, name: 'Gallery' })).toBeVisible(FIRST_LOAD)
}

/** What axe finds on the page, or only in `within`. */
async function axe(page: Page, within?: string) {
  const builder = new AxeBuilder({ page })
  const results = await (within === undefined ? builder : builder.include(within)).analyze()
  expect(
    results.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target).join(', ')}`),
  ).toEqual([])
}

const view = (page: Page) => page.locator('main .view')
const card = (page: Page, name: string) => page.getByRole('article', { name, exact: true })
const tool = (within: Page | Locator, name: string) =>
  within.getByRole('button', { name, exact: true })
const dialog = (page: Page, name: string) => page.getByRole('dialog', { name })
const notices = (page: Page) => page.locator('.notices')

/** The deep-zoom picture in the viewer. */
const deep = (page: Page) => page.getByRole('img', { name: `${STITCHED}, in deep zoom` })
/** How many CSS pixels a pixel of the picture spans, as the picture says. */
const scale = async (page: Page) => Number(await deep(page).getAttribute('data-scale'))
/** A tile of the stitched image's pyramid, at `level`, as the page asks for it. */
const tileOf = (level: number) => new RegExp(`/artifacts/mosaic_files/${level}/\\d+_\\d+\\.jpeg$`)
/** The pyramid's top level, the picture's own pixels: 3,000 across halves to 1 in 12. */
const TOP = Math.ceil(Math.log2(Math.max(MOSAIC.width, MOSAIC.height)))

/** The pointer moved off the page's tools, and their tooltips gone. */
async function away(page: Page) {
  await page.mouse.move(0, 0)
  await expect(page.getByRole('tooltip')).toHaveCount(0)
}

/** The deep-zoom picture shown, its tiles for the view all come. */
async function sharp(page: Page) {
  await expect(deep(page)).toHaveAttribute('aria-busy', 'false', FIRST_LOAD)
  await expect(deep(page)).toHaveAttribute('data-sharp', 'true', FIRST_LOAD)
}

/** The stitched image's viewer, opened from its card, once its first view is sharp. */
async function viewStitched(page: Page) {
  await tool(page, `View ${STITCHED}`).click()
  await expect(dialog(page, STITCHED)).toBeVisible()
  await sharp(page)
}

/** The navigator's box, and the part of it the view shows, in CSS pixels. */
async function navigated(page: Page) {
  const navigator = page.locator('.viewer .navigator')
  const region = navigator.locator('.displayregion')
  const [outer, inner] = [await navigator.boundingBox(), await region.boundingBox()]
  if (outer === null || inner === null) throw new Error('the navigator isn’t shown')
  return { outer, inner }
}

/** The middle of `within`, on the screen. */
async function middleOf(within: Locator) {
  const box = await within.boundingBox()
  if (box === null) throw new Error('it isn’t shown')
  return { x: box.x + box.width / 2, y: box.y + box.height / 2 }
}

/** `picture`, an image, loaded, `width` pixels across. */
async function loaded(picture: Locator, width: number) {
  await expect(picture).toBeVisible(FIRST_LOAD)
  await expect
    .poll(() => picture.evaluate((i) => (i as unknown as { naturalWidth: number }).naturalWidth))
    .toBe(width)
}

/** The sequence's frame `n`, from 1, said as the viewer says it, with its time from its record. */
function frameSaid(n: number): string {
  const seconds = (n - 1) * EVERY
  const clock = `${Math.floor(seconds / 3600)}:${String(Math.floor(seconds / 60) % 60).padStart(2, '0')}:${String(seconds % 60).padStart(2, '0')}.0`
  return `Frame ${n} of ${FRAMES}, at ${clock}`
}

/**
 * What the browser fetched, as its protocol says it: each request's URL and type, and whether its
 * response came from the browser's own cache; `finished`, those whose bodies have all come.
 */
async function watchFetches(page: Page) {
  const cdp: CDPSession = await page.context().newCDPSession(page)
  await cdp.send('Network.enable')
  const asked = new Map<string, { url: string; type: string; cached: boolean; done: boolean }>()
  cdp.on('Network.requestWillBeSent', (e) => {
    asked.set(e.requestId, { url: e.request.url, type: e.type ?? '', cached: false, done: false })
  })
  cdp.on('Network.requestServedFromCache', (e) => {
    const one = asked.get(e.requestId)
    if (one !== undefined) one.cached = true
  })
  cdp.on('Network.responseReceived', (e) => {
    const one = asked.get(e.requestId)
    if (one !== undefined && (e.response.fromDiskCache || e.response.fromPrefetchCache)) {
      one.cached = true
    }
  })
  cdp.on('Network.loadingFinished', (e) => {
    const one = asked.get(e.requestId)
    if (one !== undefined) one.done = true
  })
  return {
    of: (pattern: RegExp) => [...asked.values()].filter((one) => pattern.test(one.url)),
  }
}

/** Frame `index`'s preview, from 0, as the page asks for it. */
const previewOf = (index: number) => new RegExp(`/frames/${index}/preview$`)

test.describe('a seeded gallery', () => {
  let ids = new Map<string, string>()

  test.beforeEach(async ({ service }) => {
    ids = await seed(service, DATASETS)
  })

  test('zooms a stitched image to its pixels and back, by the keys and by the pointer', async ({
    page,
  }) => {
    const asked: string[] = []
    page.on('request', (request) => asked.push(request.url()))
    await open(page)
    await viewStitched(page)
    const viewer = dialog(page, STITCHED)
    const fitted = await scale(page)
    // All of it, smaller than its pixels: its top level isn't needed yet.
    expect(fitted).toBeLessThan(1)
    expect(asked.filter((url) => tileOf(TOP).test(url))).toEqual([])
    await expect(viewer.locator('.scale')).toHaveText(`${Math.round(fitted * 100)}%`)

    // By the keys, nearer until each pixel of the picture is a pixel of the screen or more.
    await page.keyboard.press('+')
    await expect.poll(() => scale(page)).toBeCloseTo(fitted * 1.5, 3)
    await page.keyboard.press('-')
    await expect.poll(() => scale(page)).toBeCloseTo(fitted, 3)
    let presses = 0
    while (fitted * 1.5 ** presses < 1) presses += 1
    for (let i = 0; i < presses; i += 1) await page.keyboard.press('+')
    await expect.poll(() => scale(page)).toBeCloseTo(fitted * 1.5 ** presses, 3)
    await sharp(page)
    expect(await scale(page)).toBeGreaterThanOrEqual(1)
    // Its own pixels, from the pyramid's top level.
    expect(asked.filter((url) => tileOf(TOP).test(url)).length).toBeGreaterThan(0)
    // And back.
    await page.keyboard.press('0')
    await expect.poll(() => scale(page)).toBeCloseTo(fitted, 3)
    await sharp(page)

    // By the pointer: the wheel over the picture, then a double-click.
    const middle = await middleOf(deep(page))
    await page.mouse.move(middle.x, middle.y)
    for (let i = 0; i < presses; i += 1) {
      const before = await scale(page)
      // The library takes a turn of the wheel at most each 50 ms (`minScrollDeltaTime`): one
      // turned sooner after the last is left, and turned again.
      await expect(async () => {
        await page.mouse.wheel(0, -100)
        await expect.poll(() => scale(page), { timeout: 2_000 }).toBeGreaterThan(before)
      }).toPass()
    }
    expect(await scale(page)).toBeGreaterThanOrEqual(1)
    await sharp(page)
    const wheeled = await scale(page)
    await page.mouse.dblclick(middle.x, middle.y)
    await expect.poll(() => scale(page)).toBeGreaterThan(wheeled)
    await sharp(page)
    // And back, by its button.
    await tool(viewer, 'Show all of it').click()
    await expect.poll(() => scale(page)).toBeCloseTo(fitted, 3)
    await sharp(page)
    await page.keyboard.press('Escape')
    await expect(viewer).toHaveCount(0)
  })

  test('pans the picture by a drag and the arrows, its navigator showing the view, and moving it', async ({
    page,
  }) => {
    await open(page)
    await viewStitched(page)
    const whole = await navigated(page)
    // All of it shown: the view is all of the navigator's picture.
    expect(whole.inner.width).toBeGreaterThan(whole.outer.width * 0.9)
    await page.keyboard.press('+')
    await page.keyboard.press('+')
    await expect
      .poll(async () => (await navigated(page)).inner.width)
      .toBeLessThan(whole.inner.width * 0.5)
    const near = await navigated(page)
    // Dragged left, the picture moves with the pointer: the view goes right.
    const middle = await middleOf(deep(page))
    await page.mouse.move(middle.x, middle.y)
    await page.mouse.down()
    await page.mouse.move(middle.x - 200, middle.y, { steps: 5 })
    await page.mouse.up()
    await expect.poll(async () => (await navigated(page)).inner.x).toBeGreaterThan(near.inner.x)
    const dragged = await navigated(page)
    // The arrows move the view the other way: the picture right, the view left.
    await page.keyboard.press('ArrowLeft')
    await page.keyboard.press('ArrowLeft')
    await expect.poll(async () => (await navigated(page)).inner.x).toBeLessThan(dragged.inner.x)
    await page.keyboard.press('ArrowUp')
    await expect.poll(async () => (await navigated(page)).inner.y).toBeLessThan(dragged.inner.y)
    // A click in the navigator puts the view's middle there.
    const corner = {
      x: near.outer.x + near.outer.width * 0.8,
      y: near.outer.y + near.outer.height * 0.8,
    }
    await page.mouse.click(corner.x, corner.y)
    await expect
      .poll(async () => {
        const { inner } = await navigated(page)
        return Math.hypot(
          inner.x + inner.width / 2 - corner.x,
          inner.y + inner.height / 2 - corner.y,
        )
      })
      .toBeLessThan(near.inner.width / 2)
    await sharp(page)
  })

  test('changes a picture’s looks on the screen alone, resets them, and fills the screen', async ({
    page,
  }) => {
    await open(page)
    await viewStitched(page)
    const viewer = dialog(page, STITCHED)
    // The picture's box, as the library draws it, and its filter, as the browser computes it.
    const CANVAS = "document.querySelector('.viewer .openseadragon-canvas')"
    const filter = () => page.evaluate(`getComputedStyle(${CANVAS}).filter`)
    expect(await filter()).toBe('none')
    // Brightness by its keys, to its end, and saturation by the pointer, a quarter along its track.
    const brightness = viewer.getByRole('slider', { name: 'Brightness' })
    await brightness.focus()
    await page.keyboard.press('End')
    await expect(brightness).toHaveAttribute('aria-valuetext', '200%')
    const saturation = viewer.getByRole('slider', { name: 'Saturation' })
    const track = await saturation.boundingBox()
    if (track === null) throw new Error('the saturation slider isn’t shown')
    await page.mouse.click(track.x + track.width * 0.25, track.y + track.height / 2)
    await expect(saturation).not.toHaveAttribute('aria-valuetext', '100%')
    const saturated = Number((await saturation.inputValue()).trim())
    expect(saturated).toBeLessThan(100)
    await expect.poll(filter).toBe(`brightness(2) contrast(1) saturate(${String(saturated / 100)})`)
    // The navigator is outside the picture's box, as it was.
    expect(
      await page.evaluate(`${CANVAS}.contains(document.querySelector('.viewer .navigator'))`),
    ).toBe(false)
    await tool(viewer, 'Reset the looks').click()
    await expect.poll(filter).toBe('none')
    await expect(brightness).toHaveAttribute('aria-valuetext', '100%')
    await expect(tool(viewer, 'Reset the looks')).toBeDisabled()

    // Full screen, by its button and by f; Escape leaves it first, then closes the viewer.
    const full = () => page.evaluate('document.fullscreenElement?.className ?? null')
    await tool(viewer, 'Full screen').click()
    await expect.poll(full).toContain('viewer')
    await expect(tool(viewer, 'Leave full screen')).toBeVisible()
    await sharp(page)
    await page.keyboard.press('Escape')
    await expect.poll(full).toBeNull()
    await expect(viewer).toBeVisible()
    await viewer.focus()
    await page.keyboard.press('f')
    await expect.poll(full).toContain('viewer')
    await page.keyboard.press('f')
    await expect.poll(full).toBeNull()
    await page.keyboard.press('Escape')
    await expect(viewer).toHaveCount(0)
  })

  test('steps through a sequence and plays it, each frame’s time from its record, the next two fetched ahead', async ({
    page,
  }) => {
    const fetches = await watchFetches(page)
    await open(page)
    const opener = tool(page, `View ${SEQUENCE}`)
    await opener.click()
    const viewer = dialog(page, SEQUENCE)
    await loaded(viewer.getByRole('img', { name: `${SEQUENCE}, frame 1 of ${FRAMES}` }), 320)
    await expect(viewer.getByText(frameSaid(1), { exact: true })).toBeVisible()
    // Frames 2 and 3 fetched once frame 1 is shown, and no further.
    await expect
      .poll(() => [1, 2].map((n) => fetches.of(previewOf(n)).some((one) => one.done)))
      .toEqual([true, true])
    expect(fetches.of(previewOf(3))).toEqual([])
    // The next, by its key: its picture from the browser's cache.
    await page.keyboard.press('.')
    await loaded(viewer.getByRole('img', { name: `${SEQUENCE}, frame 2 of ${FRAMES}` }), 320)
    await expect(viewer.getByText(frameSaid(2), { exact: true })).toBeVisible()
    const shown = fetches.of(previewOf(1)).filter((one) => one.type === 'Image')
    expect(shown.map((one) => one.cached)).toEqual([true])
    await expect.poll(() => fetches.of(previewOf(3)).some((one) => one.done)).toBe(true)
    // The slider, by its keys: the last, and the first again.
    const slider = viewer.getByRole('slider', { name: 'Frame' })
    await slider.focus()
    await page.keyboard.press('End')
    await expect(slider).toHaveAttribute('aria-valuetext', frameSaid(FRAMES))
    await loaded(
      viewer.getByRole('img', { name: `${SEQUENCE}, frame ${FRAMES} of ${FRAMES}` }),
      320,
    )
    await page.keyboard.press('Home')
    await expect(slider).toHaveAttribute('aria-valuetext', frameSaid(1))
    await page.keyboard.press(',')
    await expect(slider).toHaveAttribute('aria-valuetext', frameSaid(1))
    // Played by the pointer, each frame shown for 2 s: under load, the default half second could
    // go past the frame looked for before it is seen (P1.27's notes, "Under load").
    const each = viewer.getByRole('spinbutton', { name: 'Each for' })
    await each.fill('2')
    await each.press('Enter')
    await expect(each).toHaveAttribute('aria-valuenow', '2')
    await tool(viewer, 'Play the frames').click()
    await expect(viewer.getByText(frameSaid(3), { exact: true })).toBeVisible({ timeout: 15_000 })
    await tool(viewer, 'Pause').click()
    await expect(tool(viewer, 'Play the frames')).toBeVisible()
    await tool(viewer, 'Close the viewer').click()
    await expect(viewer).toHaveCount(0)
    await expect(opener).toBeFocused()
  })

  test('opens at a dataset’s path, and closing goes back to the tab’s', async ({ page }) => {
    const sequence = ids.get(SEQUENCE)
    expect(sequence).toBeDefined()
    // A link from another tab, as the Sequence tab's is.
    await open(page, 'light', `gallery/${sequence ?? ''}`)
    const viewer = dialog(page, SEQUENCE)
    await loaded(viewer.getByRole('img', { name: `${SEQUENCE}, frame 1 of ${FRAMES}` }), 320)
    await page.keyboard.press('Escape')
    await expect(viewer).toHaveCount(0)
    await expect(page).toHaveURL(/#\/gallery$/)
    // From a card, its path on the history: Back closes it.
    await tool(page, `View ${STITCHED}`).click()
    await expect(page).toHaveURL(new RegExp(`#/gallery/${ids.get(STITCHED) ?? '-'}$`))
    await sharp(page)
    await page.goBack()
    await expect(dialog(page, STITCHED)).toHaveCount(0)
    await expect(page).toHaveURL(/#\/gallery$/)
    await expect(tool(page, `View ${STITCHED}`)).toBeFocused()
  })

  test('runs a stitched image’s Stitch again by the pointer and the keyboard, saying what the service said', async ({
    page,
  }) => {
    await open(page)
    const scan = ids.get(SCAN)
    expect(scan).toBeDefined()
    const action = tool(card(page, STITCHED), 'Stitch again')
    /**
     * The service's refusal, as its job said it: the seeded scan was taken without a camera–stage
     * mapping, so `stitch` can't place its tiles, and names it. The card's dataset reached the
     * workflow's settings, and the workflow found the scan the stitched image was made of.
     */
    const refused = async () => {
      const failed = notices(page).locator('.notice').filter({ hasText: 'Stitch again failed' })
      await expect(failed).toBeVisible(FIRST_LOAD)
      await expect(failed).toContainText(`For ${STITCHED}: `)
      await expect(failed).toContainText(
        `dataset ${scan ?? '-'} was taken without a camera–stage mapping`,
      )
      // Running no more.
      await expect(notices(page).locator('.notice')).toHaveCount(1)
      await tool(failed, 'Dismiss: Stitch again failed').click()
      await expect(failed).toHaveCount(0)
    }
    await action.click()
    await refused()
    await action.focus()
    await page.keyboard.press('Enter')
    await refused()
  })
})

test.describe('on a microscope that asks for its token', () => {
  test.use({ serviceToken: true })

  test('fetches the descriptor and every tile with the token', async ({ page, service }) => {
    await seed(service, DATASETS)
    await page.addInitScript(({ key, kept }) => localStorage.setItem(key, kept), {
      key: TOKEN_KEY,
      kept: service.token,
    })
    const given: (string | undefined)[] = []
    page.on('request', (request) => {
      if (/\/artifacts\/mosaic(\.dzi|_files\/)/.test(request.url())) {
        given.push(request.headers().authorization)
      }
    })
    await open(page)
    await viewStitched(page)
    expect(given.length).toBeGreaterThan(1)
    expect(new Set(given)).toEqual(new Set([`Bearer ${service.token}`]))
  })
})

for (const theme of ['light', 'dark'] as const) {
  test.describe(`in ${theme}`, () => {
    test('the stitched image and the sequence, with looks changed, look as their baselines, and axe finds nothing', async ({
      page,
      service,
    }) => {
      test.slow()
      await seed(service, DATASETS)
      await open(page, theme)
      await viewStitched(page)
      await away(page)
      await sharp(page)
      await expect(view(page)).toHaveScreenshot(`deep-zoom-${theme}.png`)
      await axe(page)
      await page.keyboard.press('Escape')
      await tool(page, `View ${SEQUENCE}`).click()
      const viewer = dialog(page, SEQUENCE)
      await loaded(viewer.getByRole('img', { name: `${SEQUENCE}, frame 1 of ${FRAMES}` }), 320)
      const contrast = viewer.getByRole('slider', { name: 'Contrast' })
      await contrast.focus()
      for (let i = 0; i < 5; i += 1) await page.keyboard.press('ArrowRight')
      await expect(contrast).toHaveAttribute('aria-valuetext', '105%')
      await away(page)
      await expect(view(page)).toHaveScreenshot(`sequence-${theme}.png`)
      await axe(page)
    })
  })
}
