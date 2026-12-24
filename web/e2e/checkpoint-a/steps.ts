// What each of Checkpoint A's steps shows (P1.30), the same by pointer and by keyboard: the run's
// own way there is its spec's, pointer.spec.ts's or keyboard.spec.ts's; these are what it then
// sees. Each wait is for what the page shows, or for what the service says, never for a time.
import { crc32, deflateSync } from 'node:zlib'
import type { Locator, Page } from '@playwright/test'
import {
  API_PREFIX,
  CHANGE,
  FIRST_LOAD,
  button,
  colourOf,
  expect,
  live,
  liveImage,
  loaded,
  noiseOf,
  painted,
  part,
  read,
  shown,
  type Service,
} from './checkpoint.js'

/** How long one run of the six steps may take: a bound, never a wait. */
export const RUN = 240_000

/**
 * How the runs' pages are set up: the shell's viewport, the cards' times in a fixed locale and
 * zone, and each action bounded, so that one whose element never comes fails in a while, not at
 * the run's bound.
 */
export const USE = {
  viewport: { width: 1280, height: 800 },
  locale: 'en-GB',
  timezoneId: 'UTC',
  actionTimeout: 30_000,
}

/** The spiral scan's frames, for the checkpoint's run alone. */
export const SCAN_FRAMES = 3

/** What the spiral scan is asked to do: three frames, under a title of the checkpoint's. */
export const SCAN_RUN = { settings: { frames: SCAN_FRAMES }, title: 'Checkpoint A' }

/** The spiral scan's run, at its address on the service's API page (`/docs`, Swagger UI). */
export const SCAN_RUN_DOCS = '/docs#/default/start_action_api_v1_spiral_scan_run_post'

/** A field of a card or of About, by its term. */
export const field = (of: Locator, label: string) => of.locator(`dt:text-is("${label}") + dd`)

/** The Settings tab's sections, and the section shown. */
export const sectionLink = (page: Page, name: string) =>
  page
    .getByRole('navigation', { name: 'Settings’ sections' })
    .getByRole('link', { name, exact: true })
export const section = (page: Page) => page.locator('.settings-tab .section')

/** The D-pad. */
export const pad = (page: Page) => page.getByRole('group', { name: 'Move the stage' })

/** The colour of the picture laid on the slide in step 4: a green no specimen has. */
const GREEN = [40, 200, 60] as const

/** The picture laid on the slide in step 4: a PNG of `width` × `height` pixels, all green. */
export function greenPicture(width = 64, height = 48): Buffer {
  const chunk = (type: string, data: Buffer) => {
    const body = Buffer.concat([Buffer.from(type, 'latin1'), data])
    const length = Buffer.alloc(4)
    length.writeUInt32BE(data.length)
    const check = Buffer.alloc(4)
    check.writeUInt32BE(crc32(body))
    return Buffer.concat([length, body, check])
  }
  const header = Buffer.alloc(13)
  header.writeUInt32BE(width, 0)
  header.writeUInt32BE(height, 4)
  header.writeUInt8(8, 8) // eight bits a channel
  header.writeUInt8(2, 9) // red, green and blue
  const row = Buffer.alloc(1 + width * 3) // no filter, then the pixels
  for (let x = 0; x < width; x += 1) row.set(GREEN, 1 + x * 3)
  return Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    chunk('IHDR', header),
    chunk('IDAT', deflateSync(Buffer.concat(Array.from({ length: height }, () => row)))),
    chunk('IEND', Buffer.alloc(0)),
  ])
}

/** The picture, as a file chosen to upload. */
export const GREEN_FILE = { name: 'green.png', mimeType: 'image/png', buffer: greenPicture() }

/**
 * Step 1: the View tab, opened at the app's root, with the simulated specimen live: frames coming
 * over the preview's WebSocket, their rate said, and a specimen in them, not a blank.
 */
export async function viewIsLive(page: Page) {
  await expect(page).toHaveURL(/#\/view$/, FIRST_LOAD)
  await shown(page, 'View', FIRST_LOAD)
  await live(page, 5, FIRST_LOAD)
  await expect(liveImage(page)).toHaveAttribute('data-source', 'socket')
  await expect(liveImage(page).locator('.rate')).toHaveText(/^Frame rate: (?!0 )\d+(\.\d)? fps$/)
  const { signature } = await noiseOf(page)
  const spread = Math.max(...signature) - Math.min(...signature)
  expect(spread, 'the blobs, darker and lighter across the field').toBeGreaterThan(5)
}

/** Steps 2 and 3: the Control tab shown, the stage at the origin, its live image live. */
export async function controlShown(page: Page) {
  await shown(page, 'Control')
  await expect(page.locator('.where [data-axis="x"]')).toHaveText('x 0.0', FIRST_LOAD)
  await live(page, 3)
}

/** The name of the dataset a capture kept, as the Control tab says it. */
export async function capturedName(page: Page): Promise<string> {
  const captured = part(page, 'Capture').getByRole('status').filter({ hasText: 'Captured' })
  await expect(captured).toContainText('is kept in the Gallery.', CHANGE)
  const said = (await captured.textContent()) ?? ''
  const name = /(Capture .+ UTC) is kept in the Gallery\./.exec(said)?.[1]
  expect(name, said).toBeDefined()
  return name ?? ''
}

/**
 * Step 3: the capture's card in the Gallery, with where the stage was, (0, 0, 5) µm after the
 * wheel or Page Up, and the exposure it was taken at.
 */
export async function captureCard(page: Page, name: string): Promise<Locator> {
  await shown(page, 'Gallery')
  const kept = page.getByRole('list', { name: 'Datasets' }).getByRole('article', { name })
  await expect(kept).toBeVisible(CHANGE)
  await expect(kept.getByText('Capture', { exact: true })).toBeVisible()
  await expect(field(kept, 'Size')).toHaveText('1600 × 1200 px')
  await expect(field(kept, 'Position')).toHaveText('(0.0, 0.0, 5.0) µm')
  await expect(field(kept, 'Exposure')).toHaveText('10 ms')
  return kept
}

/** Step 3: the capture opened in the viewer, its preview loaded, the whole frame. */
export async function captureViewed(page: Page, name: string): Promise<Locator> {
  const viewer = page.getByRole('dialog', { name })
  await loaded(viewer.getByRole('img', { name, exact: true }), 1600)
  return viewer
}

/** Steps 3 and 6: a download the page began, of a file named as `named`, ended without failure. */
export async function downloaded(page: Page, begin: () => Promise<void>, named: RegExp) {
  const downloading = page.waitForEvent('download')
  await begin()
  const download = await downloading
  expect(download.suggestedFilename()).toMatch(named)
  expect(await download.failure()).toBeNull()
}

/** Step 4: the Settings tab shown, the service's Things described, at Display. */
export async function settingsShown(page: Page) {
  await shown(page, 'Settings')
  await expect(sectionLink(page, 'Simulation')).toBeVisible(CHANGE)
  await expect(section(page).locator('#settings-section-title')).toHaveText('Display')
}

/** Step 4: the theme chosen, dark, on the whole app. */
export async function darkTheme(page: Page) {
  await expect(page.getByRole('combobox', { name: 'Theme', exact: true })).toHaveText('Dark')
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'dark')
}

/** Step 4: the camera's exposure, as the service says it. */
export async function exposureIs(service: Service, ms: number) {
  await expect.poll(() => read(service, 'camera', 'exposure'), CHANGE).toBe(ms)
}

/** Step 4: what lies on the slide, as the service says it. */
export async function slideHolds(service: Service, kind: string, loadedOnStage = true) {
  await expect.poll(() => read(service, 'simulation', 'sample_type'), CHANGE).toBe(kind)
  await expect.poll(() => read(service, 'simulation', 'sample_loaded'), CHANGE).toBe(loadedOnStage)
}

/** Step 4: the picture laid on the slide, as the section says it and the service. */
export async function pictureLaid(page: Page, service: Service) {
  const laid = section(page).locator('.said .notice')
  await expect(laid).toContainText('Laid on the slide', CHANGE)
  await expect(laid).toContainText('green.png, 64 × 48 pixels.')
  await expect
    .poll(() => read(service, 'simulation', 'sample_image'), CHANGE)
    .toMatchObject({ name: 'green.png', width: 64, height: 48 })
  await slideHolds(service, 'image')
}

/**
 * Step 4: the camera seeing the green picture where the blobs were, in Camera's small live image:
 * its green well above its red and its blue, as no specimen of the simulator's is.
 */
export async function seesTheGreenPicture(page: Page) {
  await expect(section(page).locator('#settings-section-title')).toHaveText('Camera')
  await expect(section(page).locator('.live-image')).toBeInViewport()
  await live(page, 3)
  await expect
    .poll(async () => {
      const { red, green, blue } = await colourOf(page)
      return green > 1.5 * red && green > 1.5 * blue ? 'green' : `${red} ${green} ${blue}`
    }, CHANGE)
    .toBe('green')
}

/** A group of the Logging tab's, by its title: an invocation's, named by its Thing and action. */
export const logGroup = (page: Page, title: string) =>
  page
    .getByRole('list', { name: 'Groups of records' })
    .locator('details.group')
    .filter({ has: page.locator('.group-title', { hasText: title }) })

/** Step 5: the Logging tab, listing the capture's invocation and the picture laid. */
export async function loggingShown(page: Page) {
  await shown(page, 'Logging')
  await expect(logGroup(page, 'capture.run')).toBeVisible(CHANGE)
  await expect(logGroup(page, 'tetera_api_sim::thing')).toContainText(
    'a picture of 64 × 48 pixels lies on the simulated slide',
  )
}

/** Step 5: the capture's invocation opened, its records saying what it did. */
export async function captureLogged(page: Page) {
  const group = logGroup(page, 'capture.run')
  await expect(group).toHaveAttribute('open', '')
  await expect(group).toContainText('`capture` is queued as job')
  await expect(group).toContainText('it made dataset')
}

/** What the `system` Thing says, as far as About is read here. */
interface Facts {
  version: string
  extension_api: string
  gpus: { name: string }[]
  backend: { name: string; why: string }
}

/** Step 5: About, saying the build, the graphics cards and the backend as the service says them. */
export async function aboutShown(page: Page, service: Service) {
  await shown(page, 'About')
  const answer = await fetch(`${service.url}${API_PREFIX}/system/properties`)
  const facts = (await answer.json()) as Facts
  const fact = (key: string) => page.locator(`main .view [data-fact="${key}"] dd`)
  await expect(fact('version')).toHaveText(`Version ${facts.version}`, CHANGE)
  await expect(fact('extension-api')).toHaveText(`Version ${facts.extension_api}`)
  const cards = fact('gpus').locator('li strong')
  if (facts.gpus.length === 0) await expect(fact('gpus')).toHaveText('None found')
  else await expect(cards).toHaveText(facts.gpus.map((gpu) => gpu.name))
  const backend =
    facts.backend.name === 'cuda' ? 'CUDA, on the graphics card' : 'The processor (CPU)'
  await expect(fact('backend')).toHaveText(backend)
}

/** The spiral scan's card, the newest in the Gallery. */
export const scanCard = (page: Page) =>
  page.getByRole('list', { name: 'Datasets' }).getByRole('article', { name: /^Spiral scan / })

/**
 * Step 6: the spiral scan's card in the Gallery, with the sample's own card type, every frame
 * planned taken, from the middle where the stage stood.
 */
export async function scanCardShown(page: Page): Promise<{ scan: Locator; name: string }> {
  await shown(page, 'Gallery')
  const scan = scanCard(page)
  await expect(scan).toBeVisible(CHANGE)
  await expect(scan.getByText('Spiral scan', { exact: true })).toBeVisible()
  await expect(field(scan, 'Frames')).toHaveText(`${SCAN_FRAMES} of ${SCAN_FRAMES}`)
  await expect(field(scan, 'Centre')).toHaveText('(0.0, 0.0, 5.0) µm')
  const name = ((await scan.getByRole('heading', { level: 2 }).textContent()) ?? '').trim()
  expect(name).toMatch(/^Spiral scan /)
  return { scan, name }
}

/** Step 6: the scan in the viewer, its raw frames drawn in the page, the first of three. */
export async function scanViewed(page: Page, name: string): Promise<Locator> {
  const viewer = page.getByRole('dialog', { name })
  await expect(viewer.getByRole('img', { name: `${name}, frame 1 of ${SCAN_FRAMES}` })).toBeVisible(
    CHANGE,
  )
  await expect.poll(() => painted(page), CHANGE).toMatchObject({ width: 1600, blank: false })
  return viewer
}

export { button }
