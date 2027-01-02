// Checkpoint D's steps 1 to 5 (P4.10), the steps at the top of docs/phases/m4.md, as one person
// takes them from tab to tab, written once for both runs: `Hands` says whether they are done by
// pointer or by keyboard alone (Checkpoint C's harness). Where the two can't be done alike, each
// step says what the keyboard does instead: the viewer's wheel and drag are its + and its arrows,
// a slider's track clicked is its keys. What each step made is judged against the simulator's
// truths. Each wait is for what the page shows, or for what the service says, never for a time.
import { readFile } from 'node:fs/promises'
import type { Download, Locator, Page } from '@playwright/test'
import { expect, type Service } from '../api/service.js'
import {
  A_RUN,
  CHANGE,
  DEPTH_OF_FIELD,
  FIRST_LOAD,
  axe,
  button,
  goTo,
  outOfFields,
  position,
  region,
  tabTo,
  type Hands,
} from '../checkpoint-c/harness.js'
import { movedTo } from '../checkpoint-c/steps.js'
import * as sequence from '../features/sequence/tab.js'
import * as scan from '../features/slide-scan/tab.js'
import {
  EVEN,
  NAMES,
  RANGE_UM,
  SAME,
  START,
  emptyLight,
  focusZ,
  focusOf,
  jpegSize,
  judgedSequence,
  lastRun,
  lightOf,
  lightSaid,
  namedPoints,
  noted,
  offTruth,
  outputOf,
  overviewOf,
  pct,
  sequenceRecord,
  sinceStart,
  sizeOf,
  stitchedName,
  tilesOf,
  truths,
  zipEntries,
  type Calibrated,
  type SequenceOutput,
} from './harness.js'

/**
 * How long a scan may take, its stitch with it: the bound of its failure, not a measure. A smart
 * stack climbs through z at each site a frame at a time, and the server renders each on the CPU,
 * a second or more beside a gate's build (P4.07's notes).
 */
export const SCANNING = { timeout: 900_000 }

/** How long a site's image, or a cancel, may take, at most: a bound of failure. */
export const SITE = { timeout: 180_000 }

/** How long the timelapse may take, its minute and each point's autofocus: a bound of failure. */
export const TIMELAPSE = { timeout: 900_000 }

/** A dataset's card in the Gallery, by its name. */
export const card = (page: Page, name: string) =>
  page.getByRole('list', { name: 'Datasets' }).getByRole('article', { name, exact: true })

/** The Gallery's viewer of the dataset named `name`. */
export const viewer = (page: Page, name: string) => page.getByRole('dialog', { name })

/** A button of the viewer's, or of a card's, by its name. */
const tool = (within: Locator, name: string) => within.getByRole('button', { name, exact: true })

/** The Gallery's notices: what a card's action said. */
const notices = (page: Page) => page.locator('.notices .notice')

/**
 * `text` typed in `field`, in place of what it holds, without Enter: a name, which Enter would
 * take as the form's to act on. Clicked and filled by pointer; reached by Tab, by keyboard.
 */
async function named(page: Page, hands: Hands, field: Locator, text: string) {
  if (hands.by === 'pointer') {
    await field.click()
    await field.fill(text)
  } else {
    await tabTo(page, field)
    await page.keyboard.press('ControlOrMeta+A')
    await page.keyboard.type(text)
  }
  await expect(field).toHaveValue(text)
}

/** A download begun by `link`, clicked or reached by Tab and Enter, and saved, as it came. */
async function downloadedBy(page: Page, hands: Hands, link: Locator): Promise<Download> {
  const downloading = page.waitForEvent('download', { timeout: 120_000 })
  await hands.press(page, link)
  const download = await downloading
  expect(await download.failure()).toBeNull()
  return download
}

/**
 * The stage focused where it is, from Control, by **Autofocus** or `a`: its run begun, the last
 * run's words taken away as it begins, then its end's words, which say it is in focus, so that a
 * run that finds none fails the test as it ends; and within `within` of where the truth puts the
 * focus, µm, half the depth of field by default; or, where `within` is null, how far from it said
 * but not judged. Its line in the run's log is noted too, saying how each pass swept or stepped.
 * The focus drifts, 10 µm a minute, so each scan and the timelapse begin with it, as a person
 * would begin them, well within the autofocus's range.
 */
export async function focused(
  page: Page,
  service: Service,
  hands: Hands,
  why: string,
  within: number | null = DEPTH_OF_FIELD / 2,
) {
  await goTo(page, hands, 'Control')
  const part = region(page, 'Focus')
  if (hands.by === 'pointer') {
    await button(part, 'Autofocus').click()
  } else {
    await outOfFields(page)
    await page.keyboard.press('a')
  }
  await expect(button(part, 'Stop')).toBeVisible(CHANGE)
  const ended = part.locator('.notice')
  await expect(ended).toBeVisible(A_RUN)
  await expect(ended).toContainText('In focus')
  await expect(button(part, 'Autofocus')).toBeVisible()
  const z = (await position(service)).z
  const off = z - (await focusZ(service))
  const of = within === null ? '' : `, of ±${within.toFixed(2)}`
  noted(`autofocus ${why}`, `${off.toFixed(2)} µm from the focus${of}`)
  const { log } = await lastRun(service, 'autofocus', 'run')
  const line = log.map((one) => one.message).find((message) => message.startsWith('autofocus '))
  noted(`autofocus ${why}, as its log says`, line ?? 'nothing')
  if (within === null) return
  expect(Math.abs(off), `the stage ${off.toFixed(2)} µm from the focus`).toBeLessThanOrEqual(within)
}

// Step 1.

/** What step 1 made: the histo scan's dataset and its stitched image's, and what it said. */
export interface Scanned {
  readonly scan: string
  readonly stitched: string
  readonly sites: number
  readonly images: number
  readonly glass: number
}

/** What a histo scan that ended stitched says of itself, in its end's notice. */
const HISTO_SAID =
  /Scanned (\d+) sites, taking (\d+) images in ([^,:]+?)(?:, passing (\d+) sites? of glass by)?: the spiral [^;]+; stitched\./

/**
 * Step 1: a histo scan, stitched. The stage brought to the scan's start by Control's Move to, and
 * focused there; then P4.07's Slide Scan tab: the histo scan chosen, its range set, named and
 * started; a smart stack at each field of tissue, the glass passed by as P3.04's test of the
 * background finds it; the live mosaic growing as the scan goes (P4.05); and its end, its log
 * and its facts, stitched by P4.04's `stitch`, as the workflow stitches it by itself.
 */
export async function histoScan(page: Page, service: Service, hands: Hands): Promise<Scanned> {
  await goTo(page, hands, 'Control')
  await movedTo(page, service, hands, START)
  await focused(page, service, hands, 'at the histo scan’s start')
  const from = await position(service)

  await goTo(page, hands, 'Slide Scan')
  await expect(scan.start(page)).toBeEnabled(FIRST_LOAD)
  await hands.choose(page, scan.workflow(page), 'Histo scan')
  await expect(scan.part(page, 'New scan')).toContainText('Range')
  await hands.type(page, scan.field(page, 'Range'), String(RANGE_UM))
  await expect(scan.field(page, 'Range')).toHaveValue(String(RANGE_UM))
  await expect(page.getByRole('switch', { name: 'Stitch automatically' })).toBeChecked()
  await hands.press(page, button(scan.part(page, 'New scan'), 'More'))
  await named(page, hands, scan.field(page, 'Name'), NAMES.histo)
  await scan.free(service)
  await hands.press(page, scan.start(page))

  // Scanning: the live image until the mosaic has a frame, then the mosaic, growing.
  const scanning = scan.part(page, 'Scanning')
  await expect(scanning.getByRole('heading', { name: 'Scanning' })).toBeFocused(CHANGE)
  await expect(scan.fact(page, 'workflow')).toHaveText('Histo scan')
  // Its name once its dataset is made, as its first field's image is stored.
  await expect(scan.fact(page, 'name')).toHaveText(NAMES.histo, SITE)
  const drawn = scan.mosaic(page).locator('figcaption .drawn')
  await expect(
    scan.mosaic(page).getByRole('img', { name: /’s mosaic: \d+ images? drawn/ }),
  ).toBeVisible(SITE)
  await expect(drawn).toHaveText(/^[2-9] images drawn/, SCANNING)

  // Its end: stitched, as it says, the glass passed by.
  const ended = scan.part(page, 'Scan ended')
  await expect(ended).toBeVisible(SCANNING)
  await expect(ended.getByRole('heading', { name: 'Scan ended' })).toBeFocused()
  await expect(scan.said(page)).toContainText('The scan is done')
  await expect(scan.said(page)).toContainText(HISTO_SAID)
  const said = HISTO_SAID.exec(await scan.said(page).innerText())
  const sites = Number(said?.[1])
  const images = Number(said?.[2])
  const glass = Number(said?.[4] ?? '0')
  noted(
    'the histo scan',
    `${sites} sites, ${images} images, ${glass} of glass passed by, in ${said?.[3] ?? '?'}`,
  )
  expect(glass, 'fields of glass passed by').toBeGreaterThanOrEqual(1)
  expect(images, 'fields of tissue imaged').toBeGreaterThanOrEqual(3)
  const stitching = ended.locator('[data-stitching]')
  await expect(stitching).toHaveText(
    /^Stitched \d+ tiles into \d+ × \d+ pixels, \d+ pyramid tiles: /,
  )
  noted('the histo scan’s stitch', await stitching.innerText())
  await expect(scan.fact(page, 'taken')).toHaveText(String(images))
  await expect(scan.fact(page, 'sites')).toHaveText(`${sites}, ${glass} of them glass`)
  await expect(drawn).toHaveText(`${images} images drawn: the scan has finished`)
  // Its log: the workflow's own lines.
  await expect(scan.log(page)).toContainText(
    `Began histo scan: a spiral within ${RANGE_UM} µm of its start, a smart stack at each site`,
  )
  await expect(scan.log(page)).toContainText('glass, passed by')
  await expect(scan.log(page)).toContainText('The stage is back where the scan began')
  await expect(scan.log(page)).toContainText('The scan was stitched: Stitched')
  // Back where it began, as the service says.
  const at = await position(service)
  for (const axis of ['x', 'y', 'z'] as const) {
    expect(Math.abs(at[axis] - from[axis]), `${axis}: ${at[axis]} of ${from[axis]}`).toBeLessThan(
      0.5,
    )
  }
  await axe(page)
  return {
    scan: await scan.datasetOf(page),
    stitched: await scan.datasetOf(page, 'Open the stitched image'),
    sites,
    images,
    glass,
  }
}

// Step 2.

/** The deep-zoom picture in the viewer of `name`. */
const deep = (page: Page, name: string) => page.getByRole('img', { name: `${name}, in deep zoom` })
/** How many CSS pixels a pixel of the picture spans, as the picture says. */
const scale = async (page: Page, name: string) =>
  Number(await deep(page, name).getAttribute('data-scale'))

/** The deep-zoom picture shown, its tiles for the view all come. */
async function sharp(page: Page, name: string) {
  await expect(deep(page, name)).toHaveAttribute('aria-busy', 'false', FIRST_LOAD)
  await expect(deep(page, name)).toHaveAttribute('data-sharp', 'true', FIRST_LOAD)
}

/** The navigator's box, and the part of it the view shows, in CSS pixels. */
async function navigated(page: Page) {
  const navigator = page.locator('.viewer .navigator')
  const [outer, inner] = [
    await navigator.boundingBox(),
    await navigator.locator('.displayregion').boundingBox(),
  ]
  if (outer === null || inner === null) throw new Error('the navigator isn’t shown')
  return { outer, inner }
}

/** The middle of `within`, on the screen. */
async function middleOf(within: Locator) {
  const box = await within.boundingBox()
  if (box === null) throw new Error('it isn’t shown')
  return { x: box.x + box.width / 2, y: box.y + box.height / 2 }
}

/** Which element holds full screen, as its class names it; null where none does. */
const full = (page: Page) => page.evaluate('document.fullscreenElement?.className ?? null')

/**
 * Step 2: the stitched image, judged, then in P4.09's deep-zoom viewer. Each tile within a pixel
 * of where the simulator's truth puts it, from the stitched image's table of tiles; no seam, no
 * vignette and no dust, from its pixels (`lightOf`, harness.ts, says how), the judge's model first
 * tried on the empty slide. Then the viewer, opened from the scan's end: zoomed from all of it to
 * its pixels, by the wheel or by +, the pyramid's top level fetched; panned, by a drag or by the
 * arrows, its navigator following; all of it again; its looks changed and reset; full screen and
 * back, where no tooltip or dialog shows; and closed.
 */
export async function deepZoom(
  page: Page,
  service: Service,
  hands: Hands,
  scanned: Scanned,
  calibrated: Calibrated,
) {
  const tiles = await tilesOf(service, scanned.stitched)
  expect(tiles.length, 'the stitched image’s tiles').toBe(scanned.images)
  const off = offTruth(tiles, (await truths(service)).image_to_stage)
  noted(
    'each tile from where the truth puts it',
    `${off.map((px) => px.toFixed(2)).join(', ')} pixels`,
  )
  for (const [tile, px] of off.entries()) {
    expect(px, `tile ${tile}, ${px.toFixed(2)} pixels from its truth`).toBeLessThan(1)
  }
  const empty = await emptyLight(page, service, calibrated)
  noted('the empty slide, as its preview shows it', lightSaid(empty))
  expect(empty.least, lightSaid(empty)).toBeGreaterThanOrEqual(1 - EVEN / 2)
  expect(empty.most, lightSaid(empty)).toBeLessThanOrEqual(1 + EVEN / 2)
  // With the optics' light left in, the vignette and the dust show.
  expect(empty.plainMost - empty.plainLeast, lightSaid(empty)).toBeGreaterThan(0.2)
  const light = await lightOf(page, service, { ...scanned, tiles, calibrated })
  const medians = light.map((one) => one.median).sort((a, b) => a - b)
  const middle = medians[Math.floor(medians.length / 2)] ?? Number.NaN
  for (const one of light) {
    noted(`tile ${one.tile}’s light`, lightSaid(one))
    expect(one.least, lightSaid(one)).toBeGreaterThanOrEqual(1 - EVEN)
    expect(one.most, lightSaid(one)).toBeLessThanOrEqual(1 + EVEN)
    expect(
      Math.abs(one.median / middle - 1),
      `${lightSaid(one)}, of ${middle}`,
    ).toBeLessThanOrEqual(SAME)
  }
  noted(
    'the tiles’ light, tile to tile',
    `${pct((medians[0] ?? 0) / middle - 1)} to ${pct((medians.at(-1) ?? 0) / middle - 1)} of their median`,
  )

  // The viewer, from the scan's end.
  const name = stitchedName(NAMES.histo)
  const size = await sizeOf(service, scanned.stitched)
  const top = Math.ceil(Math.log2(Math.max(size.width, size.height)))
  const asked: string[] = []
  page.on('request', (request) => asked.push(request.url()))
  await hands.press(page, scan.link(scan.part(page, 'Scan ended'), 'Open the stitched image'))
  await expect(page).toHaveURL(new RegExp(`#/gallery/${scanned.stitched}$`))
  const shown = viewer(page, name)
  await expect(shown).toBeVisible(FIRST_LOAD)
  await sharp(page, name)
  const fitted = await scale(page, name)
  expect(fitted, 'all of it, smaller than its pixels').toBeLessThan(1)

  // From all of it to its pixels.
  let presses = 0
  while (fitted * 1.5 ** presses < 1) presses += 1
  if (hands.by === 'pointer') {
    const middle = await middleOf(deep(page, name))
    await page.mouse.move(middle.x, middle.y)
    for (let i = 0; i < presses; i += 1) {
      const before = await scale(page, name)
      // The library takes a turn of the wheel at most each 50 ms: one turned sooner is turned again.
      await expect(async () => {
        await page.mouse.wheel(0, -100)
        await expect.poll(() => scale(page, name), { timeout: 2_000 }).toBeGreaterThan(before)
      }).toPass()
    }
  } else {
    for (let i = 0; i < presses; i += 1) await page.keyboard.press('+')
    await expect.poll(() => scale(page, name)).toBeCloseTo(fitted * 1.5 ** presses, 3)
  }
  await sharp(page, name)
  const near = await scale(page, name)
  noted('zoomed', `from ${(fitted * 100).toFixed(0)} % to ${(near * 100).toFixed(0)} %`)
  expect(near, 'each pixel of the picture a pixel of the screen or more').toBeGreaterThanOrEqual(1)
  expect(
    asked.filter((url) => /\/artifacts\/mosaic_files\/(\d+)\//.exec(url)?.[1] === String(top)),
  ).not.toEqual([])

  // Panned: the navigator's view follows.
  const before = await navigated(page)
  if (hands.by === 'pointer') {
    // Dragged left, the picture moves with the pointer: the view goes right.
    const middle = await middleOf(deep(page, name))
    await page.mouse.move(middle.x, middle.y)
    await page.mouse.down()
    await page.mouse.move(middle.x - 200, middle.y, { steps: 5 })
    await page.mouse.up()
    await expect.poll(async () => (await navigated(page)).inner.x).toBeGreaterThan(before.inner.x)
  } else {
    // The arrows move the view: left, then up.
    await page.keyboard.press('ArrowLeft')
    await page.keyboard.press('ArrowLeft')
    await expect.poll(async () => (await navigated(page)).inner.x).toBeLessThan(before.inner.x)
    await page.keyboard.press('ArrowUp')
    await expect.poll(async () => (await navigated(page)).inner.y).toBeLessThan(before.inner.y)
  }
  await sharp(page, name)
  // All of it again, by its button or by 0.
  if (hands.by === 'pointer') await tool(shown, 'Show all of it').click()
  else await page.keyboard.press('0')
  await expect.poll(() => scale(page, name)).toBeCloseTo(fitted, 3)
  await sharp(page, name)

  // Its looks, on the screen alone: brightness changed, then reset.
  const CANVAS = "document.querySelector('.viewer .openseadragon-canvas')"
  const filter = () => page.evaluate(`getComputedStyle(${CANVAS}).filter`)
  expect(await filter()).toBe('none')
  const brightness = shown.getByRole('slider', { name: 'Brightness' })
  if (hands.by === 'pointer') {
    const track = await brightness.boundingBox()
    if (track === null) throw new Error('the brightness slider isn’t shown')
    await page.mouse.click(track.x + track.width * 0.75, track.y + track.height / 2)
    await expect(brightness).not.toHaveAttribute('aria-valuetext', '100%')
  } else {
    await tabTo(page, brightness)
    await page.keyboard.press('End')
    await expect(brightness).toHaveAttribute('aria-valuetext', '200%')
  }
  await expect.poll(filter).toMatch(/^brightness\((?!1\))/)
  await hands.press(page, tool(shown, 'Reset the looks'))
  await expect.poll(filter).toBe('none')
  await expect(brightness).toHaveAttribute('aria-valuetext', '100%')
  await axe(page)

  // Full screen, by its button or by f, and back.
  if (hands.by === 'pointer') {
    await tool(shown, 'Full screen').click()
    await expect.poll(() => full(page)).toContain('viewer')
    await sharp(page, name)
    await tool(shown, 'Leave full screen').click()
  } else {
    await shown.focus()
    await page.keyboard.press('f')
    await expect.poll(() => full(page)).toContain('viewer')
    await sharp(page, name)
    await page.keyboard.press('f')
  }
  await expect.poll(() => full(page)).toBeNull()
  await expect(shown).toBeVisible()

  // Closed, by its button or Escape: the Gallery's own address again.
  if (hands.by === 'pointer') await tool(shown, 'Close the viewer').click()
  else {
    await shown.focus()
    await page.keyboard.press('Escape')
  }
  await expect(shown).toHaveCount(0)
  await expect(page).toHaveURL(/#\/gallery$/)
}

// Step 3.

/** What a scan that was cancelled says it kept, in its end's notice. */
const KEPT =
  /It kept (\d+) images?, from (\d+) sites?, in [0-9.]+ s\. The stage went back to where the scan began\./

/**
 * Step 3: a 4 × 3 snake, from P4.07's tab, cancelled after a few fields: its end says what it
 * kept, and the stage is back where the scan began. Then the scan's card in the Gallery, whose
 * **Stitch** runs `stitch` with the scan's dataset in its settings (P4.09's card actions): what
 * the service's job said, in the Gallery's notice, and the stitched image's card.
 */
export async function snakeCancelled(page: Page, service: Service, hands: Hands) {
  await focused(page, service, hands, 'before the snake')
  await goTo(page, hands, 'Slide Scan')
  // The histo scan's end isn't shown again once the tab was left: its form, for another.
  await expect(scan.part(page, 'New scan')).toBeVisible(CHANGE)
  await hands.choose(page, scan.workflow(page), 'Snake scan')
  await expect(scan.part(page, 'New scan')).toContainText('each row the other way from the last')
  await hands.type(page, scan.field(page, 'Columns'), '4')
  await hands.type(page, scan.field(page, 'Rows'), '3')
  const name = scan.field(page, 'Name')
  if (!(await name.isVisible()))
    await hands.press(page, button(scan.part(page, 'New scan'), 'More'))
  await named(page, hands, name, NAMES.snake)
  await scan.free(service)
  const began = await position(service)
  await hands.press(page, scan.start(page))
  const scanning = scan.part(page, 'Scanning')
  await expect(scanning.getByRole('heading', { name: 'Scanning' })).toBeFocused(CHANGE)
  await expect(scan.fact(page, 'workflow')).toHaveText('Snake scan')
  // A few fields, then cancelled.
  await expect(scan.fact(page, 'taken')).toHaveText(/^([2-9]|1[01]) of 12$/, SCANNING)
  await hands.press(page, button(scanning, 'Cancel'))
  const ended = scan.part(page, 'Scan ended')
  await expect(ended).toBeVisible(SITE)
  await expect(ended.getByRole('heading', { name: 'Scan ended' })).toBeFocused()
  await expect(scan.said(page)).toContainText('The scan was cancelled')
  await expect(scan.said(page)).toContainText(KEPT)
  const kept = Number(KEPT.exec(await scan.said(page).innerText())?.[1])
  noted('the snake, cancelled', `it kept ${kept} of its 12 fields`)
  await expect(scan.log(page)).toContainText('The stage is back where the scan began')
  await expect(scan.log(page)).toContainText('was cancelled')
  const at = await position(service)
  for (const axis of ['x', 'y', 'z'] as const) {
    expect(Math.abs(at[axis] - began[axis]), `${axis}: ${at[axis]} of ${began[axis]}`).toBeLessThan(
      0.5,
    )
  }
  const dataset = await scan.datasetOf(page)
  await axe(page)

  // Stitched from its card in the Gallery.
  await goTo(page, hands, 'Gallery')
  const snake = card(page, NAMES.snake)
  await expect(snake).toBeVisible(FIRST_LOAD)
  await expect(snake).toContainText('Scan')
  await hands.press(page, tool(snake, 'Stitch'))
  const done = notices(page).filter({ hasText: 'Stitch: done' })
  await expect(done).toBeVisible(SCANNING)
  await expect(done).toContainText(`For ${NAMES.snake}.`)
  await expect(done).toContainText(new RegExp(`Stitched ${kept} tiles into \\d+ × \\d+ pixels`))
  noted('the snake’s stitch, from its card', (await done.innerText()).replace(/\s+/g, ' '))
  await expect(card(page, stitchedName(NAMES.snake))).toBeVisible(CHANGE)
  await expect(card(page, stitchedName(NAMES.snake))).toContainText('Stitched image')
  await axe(page)
  return { dataset, kept }
}

// Step 4.

/**
 * Step 4: the downloads, from the Gallery's cards: the histo scan's ZIP, with its frames, one for
 * each image, its records and its log; and its stitched image's overview, a JPEG, the largest
 * level of its pyramid no side of which is over 2,048 pixels (P4.04's first download).
 */
export async function downloads(page: Page, service: Service, hands: Hands, scanned: Scanned) {
  await goTo(page, hands, 'Gallery')
  const histo = card(page, NAMES.histo)
  await expect(histo).toBeVisible(FIRST_LOAD)
  const zip = await downloadedBy(page, hands, histo.getByRole('link', { name: 'Everything (ZIP)' }))
  expect(zip.suggestedFilename()).toMatch(/\.zip$/)
  const entries = zipEntries(await readFile(await zip.path()))
  const names = entries.map((entry) => entry.name)
  const frames = names.filter((one) => /^frames\/\d+\.raw$/.test(one))
  noted('the scan’s ZIP', `${entries.length} entries, ${frames.length} frames`)
  expect(frames.length, names.join(', ')).toBe(scanned.images)
  for (const wanted of ['metadata.json', 'artifacts/scan.json', 'artifacts/scan.log']) {
    expect(names, names.join(', ')).toContain(wanted)
  }
  const stitched = card(page, stitchedName(NAMES.histo))
  const overview = await downloadedBy(
    page,
    hands,
    stitched.getByRole('link', { name: 'Overview (JPEG)' }),
  )
  expect(overview.suggestedFilename()).toMatch(/\.jpe?g$/)
  const shown = jpegSize(await readFile(await overview.path()))
  const size = await sizeOf(service, scanned.stitched)
  noted('the overview', `${shown?.width} × ${shown?.height} of ${size.width} × ${size.height}`)
  expect(shown).toEqual(overviewOf(size))
  await axe(page)
}

// Step 5.

/**
 * Step 5: a timelapse, P4.08's Sequence tab running P4.06's `sequence`: a minute, a frame every
 * 10 s, autofocus before each over the workflow's own range, 120 µm, against the simulator's
 * drift. Judged by what the service wrote of it, its result, its record and its log, as
 * `judgedSequence` judges them: every point taken or skipped as ADR-0050's rule allows, none
 * taken early, no autofocus failed, the run ended by itself. On a quiet machine all seven are
 * taken; a point whose interval passed while the work before it ran is skipped, as under a
 * gate's load (P4.10's notes). At least two frames, to step and play: the failure's bound, as a
 * timeout is. The Gallery holds the frames the record lists, no more and no fewer, each in focus
 * as the truth puts the focus when it was taken; and the focus at the last frame is more than
 * half the depth of field from where the stage stood as the timelapse began, where a stage that
 * autofocus never moved would have stayed, so that each frame in focus shows the autofocus
 * followed the drift. The last frame is exposed a minute or more after the start, however the
 * points' work runs, by the rule: the last point is due then, and the sequence ends without it
 * only once its interval has passed too, during the work before, which had only its frame's
 * capture left. Then the frames in the Gallery's viewer: each stepped to in turn, by its slider
 * or its keys, said with its time as the record has it, then all played, to the last.
 */
export async function timelapse(page: Page, service: Service, hands: Hands) {
  await focused(page, service, hands, 'before the timelapse')
  // Where a stage that autofocus never moved would stay for every frame.
  const before = (await position(service)).z
  await goTo(page, hands, 'Sequence')
  await expect(sequence.start(page)).toBeEnabled(FIRST_LOAD)
  await hands.type(page, sequence.field(page, 'Interval'), '10')
  await hands.type(page, sequence.duration(page, 'Minutes'), '1')
  await hands.type(page, sequence.duration(page, 'Seconds'), '0')
  await hands.press(page, sequence.autofocus(page))
  await expect(sequence.autofocus(page)).toBeChecked()
  await expect(sequence.field(page, 'Autofocus range')).toHaveValue('120')
  await named(page, hands, sequence.field(page, 'Name'), NAMES.timelapse)
  await expect(sequence.plan(page)).toHaveText('7 frames, one every 10 s for 1 min 00 s.')
  await hands.press(page, sequence.start(page))
  const running = sequence.part(page, 'Running')
  await expect(running.getByRole('heading', { name: 'Running' })).toBeFocused(CHANGE)
  await expect(sequence.doing(page)).toContainText('Point 0: focusing', SITE)

  const ended = sequence.part(page, 'Sequence ended')
  await expect(ended).toBeVisible(TIMELAPSE)
  await expect(ended.getByRole('heading', { name: 'Sequence ended' })).toBeFocused()
  await expect(sequence.said(page)).toContainText('The sequence is done')
  const dataset = await sequence.datasetOf(page)

  // What the service wrote of it: its result, its record and its log.
  const run = await lastRun(service, 'sequence', 'run')
  const output = outputOf(run) as SequenceOutput
  expect(output.dataset, 'the dataset its result names').toBe(dataset)
  const record = await sequenceRecord(service, dataset)
  const taken = record.taken.length
  const skipping = record.skipped.length === 0 ? 'none' : namedPoints(record.skipped)
  // Noted before it is judged, so that a run that fails says what it did.
  noted('the timelapse', `${taken} frames of its ${record.points} points, skipping ${skipping}`)
  const seconds = (ms: number) => `${(ms / 1_000).toFixed(1)} s`
  noted(
    'each point taken',
    record.taken
      .map(
        (one) =>
          `${one.point} at ${seconds(one.exposed_ms)}, due ${seconds(one.due_ms)}` +
          (one.autofocus_error === null ? '' : `, its autofocus failed: ${one.autofocus_error}`),
      )
      .join('; '),
  )
  // Each autofocus's frames, as its line in the log says them, and any pass swept again.
  noted(
    'each autofocus',
    run.log
      .map((line) =>
        /: (\d+) coarse and (\d+) fine frames.*?(; swept again.*)?$/.exec(line.message),
      )
      .filter((said) => said !== null)
      .map((said) => `${said[1]} coarse and ${said[2]} fine${said[3] ?? ''}`)
      .join('; '),
  )
  const skips = judgedSequence(output, record, run.log)
  for (const skip of skips) {
    noted('a skip', `${namedPoints(skip.points)}, said at ${seconds(skip.at_ms)}`)
  }
  expect(taken, 'frames taken, at least two to step and play').toBeGreaterThanOrEqual(2)
  // The tab says the same.
  await expect(sequence.said(page)).toContainText(
    `Took ${taken} frames of its ${record.points} points in `,
  )
  await expect(sequence.said(page)).toContainText(`, skipping ${skipping}.`)
  await expect(sequence.fact(page, 'taken')).toHaveText(`${taken} of ${record.points}`)
  await expect(sequence.fact(page, 'skipped')).toHaveText(String(record.skipped.length))

  // The Gallery's frames, the record's, each in focus, as the truth puts the focus when it was
  // taken.
  const seen = await focusOf(service, dataset)
  expect(
    seen.map((one) => [one.frame, one.point]),
    'the frames the Gallery gives, the record’s',
  ).toEqual(record.taken.map((one) => [one.frame, one.point]))
  noted(
    'each frame from the focus then',
    seen.map((one) => `point ${one.point} ${(one.z - one.focus).toFixed(2)} µm`).join(', '),
  )
  for (const one of seen) {
    expect(
      Math.abs(one.z - one.focus),
      `point ${one.point}'s frame ${(one.z - one.focus).toFixed(2)} µm from the focus then`,
    ).toBeLessThanOrEqual(DEPTH_OF_FIELD / 2)
  }
  const last = seen.at(-1)!
  const away = last.focus - before
  noted(
    'the focus at the last frame',
    `${away.toFixed(2)} µm from where the stage stood as the timelapse began`,
  )
  expect(Math.abs(away), 'a stage autofocus never moved, out of focus by then').toBeGreaterThan(
    DEPTH_OF_FIELD / 2,
  )
  await axe(page)

  // In the Gallery's viewer: each frame stepped to, then all played.
  await hands.press(page, sequence.link(ended, 'Open it in the Gallery'))
  await expect(page).toHaveURL(new RegExp(`#/gallery/${dataset}$`))
  const shown = viewer(page, NAMES.timelapse)
  const frameSaid = (n: number) =>
    `Frame ${n} of ${taken}, at ${sinceStart(record.taken[n - 1]!.exposed_ms)}`
  const picture = (n: number) =>
    shown.getByRole('img', { name: `${NAMES.timelapse}, frame ${n} of ${taken}` })
  await expect(picture(1)).toBeVisible(FIRST_LOAD)
  const slider = shown.getByRole('slider', { name: 'Frame' })
  await expect(slider).toHaveAttribute('aria-valuetext', frameSaid(1))
  const track = await slider.boundingBox()
  if (track === null) throw new Error('the frame slider isn’t shown')
  // Its track clicked where frame `n` lies along it, from 2 px in at either end.
  const along = (n: number) => ({
    x: track.x + 2 + ((track.width - 4) * (n - 1)) / (taken - 1),
    y: track.y + track.height / 2,
  })
  for (let n = 2; n <= taken; n++) {
    // The next, by its step along the slider's track, or by the viewer's key.
    if (hands.by === 'pointer') await page.mouse.click(along(n).x, along(n).y)
    else await page.keyboard.press('.')
    await expect(slider).toHaveAttribute('aria-valuetext', frameSaid(n))
    await expect(picture(n)).toBeVisible()
  }
  // Back to the first: the track's start, or the slider's own key.
  if (hands.by === 'pointer') await page.mouse.click(along(1).x, along(1).y)
  else {
    await tabTo(page, slider)
    await page.keyboard.press('Home')
  }
  await expect(slider).toHaveAttribute('aria-valuetext', frameSaid(1))
  // Played, each frame for 2 s: under load, the default half second could go past the frame
  // looked for before it is seen (P1.27's notes). Each frame shows for that long once drawn, so
  // each is seen in turn, to the last, where the playing stops by itself.
  const each = shown.getByRole('spinbutton', { name: 'Each for' })
  await hands.type(page, each, '2')
  await expect(each).toHaveAttribute('aria-valuenow', '2')
  await hands.press(page, tool(shown, 'Play the frames'))
  await expect(tool(shown, 'Pause')).toBeVisible()
  for (let n = 2; n <= taken; n++) {
    await expect(slider).toHaveAttribute('aria-valuetext', frameSaid(n), { timeout: 30_000 })
  }
  await expect(tool(shown, 'Play the frames')).toBeVisible({ timeout: 30_000 })
  await expect(slider).toHaveAttribute('aria-valuetext', frameSaid(taken))
  await axe(page)
  if (hands.by === 'pointer') await tool(shown, 'Close the viewer').click()
  else {
    await shown.focus()
    await page.keyboard.press('Escape')
  }
  await expect(shown).toHaveCount(0)
  // Its card, with its frames.
  await expect(card(page, NAMES.timelapse)).toContainText(`${taken} of ${record.points}`)
}
