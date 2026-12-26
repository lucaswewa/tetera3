// The sign-in in a browser (P2.22), against a service that asks for its token (ADR-0033):
// tetera-server with the simulated stage and camera, on loopback but asking every caller for the
// token in its data root, as one on the lab's network does (e2e/api/service.ts), through the dev
// server.
//
// The app asks for the token once, says a wrong one, and then works with it: the live image's
// socket, a picture laid on the simulated slide by the upload, a capture and its download, and
// after a reload, at once. With datasets seeded and the log kept in a file, the Gallery's
// thumbnails, viewer and downloads, and the log file's download, each fetched with the token. A
// token kept from before that the microscope refuses is said; signing out forgets it, once asked,
// and the app asks again. Then the dialog's look in both themes, as it asks and with a wrong token
// said, the rail's foot with the sign-out, and the sign-out's confirmation, with axe finding
// nothing in each. Each wait is for what the page shows, or for what the service says, never for a
// time.
import { readFile, stat, writeFile } from 'node:fs/promises'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { crc32, deflateSync } from 'node:zlib'
import AxeBuilder from '@axe-core/playwright'
import type { Download, Locator, Page } from '@playwright/test'
import { API_PREFIX, expect, test, type Service } from '../../api/service.js'
import { BURST, DATASETS, SLIDES } from '../gallery/datasets.js'
import { seed } from '../gallery/seed.js'

type Theme = 'light' | 'dark'

test.use({
  viewport: { width: 1280, height: 800 },
  locale: 'en-GB',
  timezoneId: 'UTC',
  serviceDevices: { stage: 'sim-stage', camera: 'sim-camera' },
  serviceToken: true,
})

/**
 * The first wait after the page opens: the dev server may be transforming the tab's modules for
 * the first time, and the service starting its devices, so it is never the tightest.
 */
const FIRST_LOAD = { timeout: 30_000 }

/** Where the app keeps the token in the browser: the API's `TOKEN_KEY`. */
const TOKEN_KEY = 'tetera.token'

/** A token in the form one takes, but not the microscope's. */
const WRONG = 'not-the-microscopes-token-0000'

/**
 * The stylesheet applied while the dialogs' screenshots are taken: the tab behind them hidden, as
 * their rounded corners are drawn over it, and other phases fill it.
 */
const NO_VIEW = fileURLToPath(new URL('no-view.css', import.meta.url))

/** The app at `#/<route>`, in `theme`, kept before it starts. */
async function open(page: Page, route: string, theme: Theme = 'light') {
  await page.addInitScript(
    (look) => localStorage.setItem('tetera.look', look),
    JSON.stringify({ theme, accent: 'magenta' }),
  )
  await page.goto(`/#/${route}`)
}

/** The service's token kept in the browser before each load, as one given before would be. */
async function keep(page: Page, token: string) {
  await page.addInitScript(({ key, kept }) => localStorage.setItem(key, kept), {
    key: TOKEN_KEY,
    kept: token,
  })
}

/** The token the browser keeps, if it keeps one. */
const kept = (page: Page) => page.evaluate((key) => localStorage.getItem(key), TOKEN_KEY)

/** What axe finds on the page, or only in `within`, for what hides the rest, as a dialog does. */
async function axe(page: Page, within?: string) {
  const builder = new AxeBuilder({ page })
  const results = await (within === undefined ? builder : builder.include(within)).analyze()
  expect(
    results.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target).join(', ')}`),
  ).toEqual([])
}

/** What the service says of `property` of `thing`, asked straight, with its token. */
async function read(service: Service, thing: string, property: string): Promise<unknown> {
  const answer = await fetch(`${service.url}${API_PREFIX}/${thing}/${property}`, {
    headers: { Authorization: `Bearer ${service.token}` },
  })
  expect(answer.status).toBe(200)
  return answer.json()
}

/** A PNG of `width` × `height` grey pixels, as a file to upload. */
function png(width: number, height: number): Buffer {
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
  const row = Buffer.alloc(1 + width * 3, 0x80)
  row.writeUInt8(0, 0) // no filter
  const pixels = Buffer.concat(Array.from({ length: height }, () => row))
  return Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    chunk('IHDR', header),
    chunk('IDAT', deflateSync(pixels)),
    chunk('IEND', Buffer.alloc(0)),
  ])
}

const signInDialog = (page: Page) =>
  page.getByRole('dialog', { name: 'Sign in to the microscope', exact: true })
const tokenField = (page: Page) => signInDialog(page).getByLabel('Token', { exact: true })
const signOutDialog = (page: Page) =>
  page.getByRole('dialog', { name: 'Sign out of the microscope?', exact: true })
const rail = (page: Page) => page.getByRole('navigation', { name: 'Tabs' })
const signOutButton = (page: Page) =>
  rail(page).getByRole('button', { name: 'Sign out of the microscope', exact: true })
const tab = (page: Page, name: string) => rail(page).getByRole('link', { name, exact: true })
const view = (page: Page) => page.locator('main .view')
const button = (within: Page | Locator, name: string) =>
  within.getByRole('button', { name, exact: true })
const card = (page: Page, name: string) => page.getByRole('article', { name, exact: true })

/** `token` typed in the dialog, and sent. */
async function signIn(page: Page, token: string) {
  await tokenField(page).fill(token)
  await button(signInDialog(page), 'Sign in').click()
}

/** The live image drawing the camera's frames, as its canvas counts them. */
async function framesDrawn(page: Page) {
  const canvas = page.getByRole('img', { name: 'The live image', exact: true })
  await expect
    .poll(async () => Number((await canvas.getAttribute('data-frames')) ?? 0), FIRST_LOAD)
    .toBeGreaterThan(0)
}

/** `picture`, an image, loaded from an object URL, `width` pixels across. */
async function loaded(picture: Locator, width: number) {
  await expect(picture).toHaveAttribute('src', /^blob:/)
  await expect
    .poll(() => picture.evaluate((i) => (i as unknown as { naturalWidth: number }).naturalWidth))
    .toBe(width)
}

/** What `link` downloads once pressed, saved whole. */
async function downloaded(page: Page, link: Locator): Promise<Download> {
  const downloading = page.waitForEvent('download')
  await link.click()
  const download = await downloading
  expect(await download.failure()).toBeNull()
  return download
}

/** The pointer moved off the page's tools, and their tooltips gone. */
async function away(page: Page) {
  await page.mouse.move(640, 799)
  await expect(page.getByRole('tooltip')).toHaveCount(0)
}

test('asks for the token once, says a wrong one, and then works, the upload among it', async ({
  page,
  service,
}) => {
  // Four tabs, each loaded by the dev server for the first time when the run is cold.
  test.slow()
  await open(page, 'view')
  const dialog = signInDialog(page)
  await expect(dialog).toBeVisible(FIRST_LOAD)
  await expect(dialog).toContainText(
    'The microscope is on the lab’s network, and asks this browser for its token.',
  )
  await expect(dialog).toContainText('network\\token.txt')
  await expect(tokenField(page)).toBeFocused()

  // A wrong one is said, and kept nowhere.
  await tokenField(page).fill(WRONG)
  await tokenField(page).press('Enter')
  await expect(dialog).toContainText('The microscope refused that token. Check it, and try again.')
  await expect(tokenField(page)).toHaveAttribute('aria-invalid', 'true')
  await expect(tokenField(page)).toBeFocused()
  expect(await kept(page)).toBeNull()

  // The right one, kept, and the live image's socket given it.
  await signIn(page, service.token)
  await expect(dialog).toHaveCount(0)
  expect(await kept(page)).toBe(service.token)
  await framesDrawn(page)
  await expect(signOutButton(page)).toBeVisible()

  // A picture laid on the slide, its bytes the call's body.
  await tab(page, 'Settings').click()
  await page
    .getByRole('navigation', { name: 'Settings’ sections' })
    .getByRole('link', { name: 'Simulation', exact: true })
    .click()
  const section = page.locator('.settings-tab .section')
  await section
    .getByLabel('A picture to lay on the slide', { exact: true })
    .setInputFiles({ name: 'slide.png', mimeType: 'image/png', buffer: png(64, 48) })
  await button(section, 'Lay it on the slide').click()
  await expect(section.locator('.said .notice')).toContainText('slide.png, 64 × 48 pixels.')
  await expect
    .poll(() => read(service, 'simulation', 'sample_image'))
    .toMatchObject({ name: 'slide.png', width: 64, height: 48 })

  // A capture, and its picture downloaded, named as its link is.
  await tab(page, 'Control').click()
  const capture = page.getByRole('region', { name: 'Capture', exact: true })
  await button(capture, 'Capture').click()
  const captured = capture.getByRole('status').filter({ hasText: 'Captured' })
  const picture = await downloaded(page, captured.getByRole('link', { name: 'Picture (JPEG)' }))
  expect(picture.suggestedFilename()).toBe('preview.jpg')
  const jpeg = await readFile(await picture.path())
  expect([...jpeg.subarray(0, 2)]).toEqual([0xff, 0xd8])
  await expect(signInDialog(page)).toHaveCount(0)

  // Kept for the next visit: the app works at once, and asks nothing.
  await tab(page, 'View').click()
  await page.reload()
  await framesDrawn(page)
  await expect(signOutButton(page)).toBeVisible()
  await expect(signInDialog(page)).toHaveCount(0)
})

test('fetches the Gallery’s thumbnails, viewer and downloads, and the log file, with the token', async ({
  page,
  service,
}) => {
  // The service started again after the seed, and three tabs loaded for the first time.
  test.slow()
  // The service logging at Info to a file of its own, as it starts again after the seed.
  const config = join(service.folder, 'tetera.toml')
  const text = await readFile(config, 'utf8')
  const logging = text
    .replace('filter = "warn"', 'filter = "info"')
    .replace('file = false', 'file = true')
  expect(logging).not.toBe(text)
  await writeFile(config, logging)
  await seed(service, DATASETS)
  await keep(page, service.token)
  await open(page, 'gallery')
  await expect(page.getByRole('heading', { level: 1, name: 'Gallery' })).toBeVisible(FIRST_LOAD)

  const burst = card(page, BURST)
  const opener = button(burst, `View ${BURST}`)
  await loaded(opener.locator('img'), 160)
  await opener.click()
  const viewer = page.getByRole('dialog', { name: BURST })
  await loaded(viewer.getByRole('img', { name: `${BURST}, frame 1 of 5` }), 320)
  await page.keyboard.press('.')
  await loaded(viewer.getByRole('img', { name: `${BURST}, frame 2 of 5` }), 320)
  await page.keyboard.press('Escape')
  await expect(viewer).toHaveCount(0)

  // A dataset's ZIP, held whole in the browser, then saved as the service names it.
  const slide = card(page, SLIDES[14] ?? '')
  const zip = await downloaded(page, slide.getByRole('link', { name: 'Everything (ZIP)' }))
  expect(zip.suggestedFilename()).toBe(`${SLIDES[14]}.zip`)
  const archive = await readFile(await zip.path())
  expect(archive.subarray(0, 2).toString('latin1')).toBe('PK')
  test.info().annotations.push({
    type: 'zip',
    description: `${(await stat(await zip.path())).size} bytes`,
  })

  // This run's log, named as its link names it.
  await tab(page, 'Logging').click()
  const file = view(page).locator('[data-run="this"]')
  const log = await downloaded(page, file.getByRole('link', { name: 'This run’s log' }))
  expect(log.suggestedFilename()).toBe('tetera-server.log')
  expect(await readFile(await log.path(), 'utf8')).toMatch(/INFO/)
  await expect(signInDialog(page)).toHaveCount(0)
})

test('says a token kept from before is refused, and signs out once asked', async ({
  page,
  service,
}) => {
  await open(page, 'about')
  await expect(signInDialog(page)).toBeVisible(FIRST_LOAD)
  // One kept from before the microscope's token changed: refused, and forgotten.
  await page.evaluate(({ key, token }) => localStorage.setItem(key, token), {
    key: TOKEN_KEY,
    token: WRONG,
  })
  await page.reload()
  await expect(signInDialog(page)).toContainText(
    'The microscope refused the token this browser kept. It may have a new one.',
    FIRST_LOAD,
  )
  expect(await kept(page)).toBeNull()
  await signIn(page, service.token)
  await expect(signInDialog(page)).toHaveCount(0)

  // Asked first: cancelled, it stays signed in.
  await signOutButton(page).click()
  const asking = signOutDialog(page)
  await expect(asking).toContainText(
    'This browser forgets the microscope’s token, and asks for it again before anything else.',
  )
  await button(asking, 'Cancel').click()
  await expect(asking).toHaveCount(0)
  await expect(signOutButton(page)).toBeFocused()
  expect(await kept(page)).toBe(service.token)

  // Signed out: forgotten, and asked for again.
  await signOutButton(page).click()
  await button(signOutDialog(page), 'Sign out').click()
  await expect(signInDialog(page)).toContainText(
    'This browser signed out of the microscope. Give its token to sign in again.',
  )
  await expect(tokenField(page)).toBeFocused()
  await expect(signOutButton(page)).toHaveCount(0)
  expect(await kept(page)).toBeNull()
  await signIn(page, service.token)
  await expect(signInDialog(page)).toHaveCount(0)
  expect(await kept(page)).toBe(service.token)
})

for (const theme of ['light', 'dark'] as const) {
  test.describe(`in the ${theme} theme`, () => {
    test('the sign-in looks as its baselines, asking and with a wrong token said, and axe finds nothing', async ({
      page,
      service,
    }) => {
      expect(service.running).toBe(true)
      await open(page, 'about', theme)
      const dialog = signInDialog(page)
      await expect(dialog).toBeVisible(FIRST_LOAD)
      await expect(dialog).toHaveScreenshot(`sign-in-${theme}.png`, { stylePath: NO_VIEW })
      await axe(page, '[role="dialog"]')
      await signIn(page, WRONG)
      await expect(tokenField(page)).toHaveAttribute('aria-invalid', 'true')
      await expect(button(dialog, 'Sign in')).toBeVisible()
      await expect(dialog).toHaveScreenshot(`sign-in-refused-${theme}.png`, { stylePath: NO_VIEW })
      await axe(page, '[role="dialog"]')
    })

    test('the rail’s sign-out and its confirmation look as their baselines, and axe finds nothing', async ({
      page,
      service,
    }) => {
      await keep(page, service.token)
      await open(page, 'about', theme)
      await expect(signOutButton(page)).toBeVisible(FIRST_LOAD)
      await away(page)
      await expect(page.locator('.rail .foot')).toHaveScreenshot(`rail-foot-${theme}.png`, {
        mask: [page.locator('[data-place="status"]')],
      })
      await axe(page, 'nav.rail')
      await signOutButton(page).click()
      const asking = signOutDialog(page)
      await expect(asking).toBeVisible()
      await expect(asking).toHaveScreenshot(`sign-out-${theme}.png`, { stylePath: NO_VIEW })
      await axe(page, '[role="dialog"]')
    })
  })
}
