// Checkpoint B's fourth step (P2.19): extensions, against the server with configs/checkpoint-b.toml's
// devices, the simulated stage and, as its camera, the device library's `example-camera`, named
// before the library is installed: the status says the camera's role is empty, and why. Three
// packages, each made with tetera-kit (kit.ts), are uploaded in Settings › Extensions: a Rust
// extension's, a library; a Python extension's; and the device library's, P2.25's fixture. A
// package that is refused says why: a file that isn't one, by its zip guard. The page says each
// waits for a restart, which it can't make of a server run in a console, as every test's is: so
// the server is stopped and started again where it runs, as the script restarts it, and the
// installed service's restart from the app is step 7's. Then all three are listed, loaded; the
// View tab shows the library's camera live, its test pattern moving; and the Python extension's
// node, chosen for the live view, shows working: what is below its level, half the pattern,
// black. By pointer, by keyboard alone, and the looks in both themes, with axe on each route and
// dialog the step opens. Each wait is for what the page shows, or for what the service says,
// never for a time.
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import type { Locator, Page } from '@playwright/test'
import {
  FIRST_LOAD,
  RUN,
  THEMES,
  USE,
  apart,
  away,
  axe,
  blackShare,
  button,
  choose,
  deviceLine,
  devicesOf,
  expect,
  indicator,
  inTheme,
  live,
  read,
  section,
  sectionLink,
  shown,
  signature,
  statusDetails,
  tabLink,
  tabTo,
  tabs,
  test,
  view,
  withEnvironment,
  type Service,
} from './harness.js'
import { DEVICES, EXTENSIONS, THRESHOLD, installed, packed, type Extension } from './kit.js'

/**
 * The stylesheet applied while the status dialog's screenshot is taken, as power.spec.ts applies it:
 * the live image hidden behind the dialog, and the time the status last changed as wide whatever
 * the date, as its mask is as wide as it (P4.11's notes).
 */
const STATUS_LOOK = fileURLToPath(new URL('no-live-image.css', import.meta.url))

/** The step's configuration, and its devices. */
const CONFIG = 'checkpoint-b.toml'
const NAMED = devicesOf(CONFIG)
const CAMERA = NAMED.camera ?? ''

/**
 * The live view's node the step chooses: the Python extension's, as the app offers it, at its
 * own version, which is the SDK's default as its decorator names none, not its package's.
 */
const NODE = 'samples.threshold 1.0.0'

/**
 * How long the server may take to start again with the packages: the Python extension's
 * environment made by uv, from its cache, and its worker started, before it serves.
 */
const BACK = { timeout: 60_000 }

/** A file that isn't a package, as a person might choose by mistake. */
const NOT_A_PACKAGE = {
  name: 'notes.tetx',
  mimeType: 'application/octet-stream',
  buffer: Buffer.from('These are notes, not a package.'),
}

test.use({ ...USE, serviceDevices: NAMED })

let restore = () => {}
test.beforeAll(() => {
  // uv kept off the network, as the kit's packing and the server's environments need nothing
  // that its cache doesn't hold (P2.13).
  restore = withEnvironment({ UV_OFFLINE: '1' })
})
test.afterAll(() => restore())

// Settings › Extensions, as P2.17 draws it.
const extensionsPart = (page: Page, id: string) =>
  section(page).locator(`[aria-labelledby="${id}"]`)
const listedPart = (page: Page) => extensionsPart(page, 'extensions-installed')
const uploadPart = (page: Page) => extensionsPart(page, 'extensions-install')
const livePart = (page: Page) => extensionsPart(page, 'extensions-live-node')
const restartPart = (page: Page) => section(page).locator('.restart')
const chooser = (page: Page) =>
  uploadPart(page).getByLabel('A package, a .tetx file', { exact: true })
const row = (page: Page, id: string) => listedPart(page).locator(`[data-extension="${id}"]`)
const startOf = (listed: Locator, which: 'now' | 'next') =>
  listed.locator(`[data-start="${which}"] dd`)
const nodeChooser = (page: Page) => livePart(page).getByRole('combobox', { name: 'Node' })
const smallImage = (page: Page) => livePart(page).locator('.live-image')

/** The three packages, made with the kit in a folder of the test's own. */
async function madeWithTheKit(service: Service): Promise<string[]> {
  const files: string[] = []
  for (const extension of EXTENSIONS)
    files.push(await packed(extension, join(service.folder, 'made')))
  return files
}

/** The status's details: the camera's role empty, at Degraded, saying why. */
async function cameraEmpty(details: Locator): Promise<void> {
  const camera = deviceLine(details, 'camera')
  await expect(camera.locator('.kind')).toHaveText(CAMERA, FIRST_LOAD)
  await expect(camera.locator('.level')).toHaveText('Degraded')
  await expect(camera.locator('.reasons li')).toHaveText([
    new RegExp(`^it wasn't made: .*no device \`${CAMERA}\` is registered`),
  ])
  await expect(deviceLine(details, 'stage').locator('.level')).toHaveText('Healthy')
}

/** The upload of `extension` said, and its row waiting for the next start. */
async function installedForTheNextStart(page: Page, extension: Extension): Promise<void> {
  const said = uploadPart(page).locator('.notice')
  await expect(said).toContainText(
    `${extension.name} ${extension.version} is installed, for the next start.`,
  )
  const listed = row(page, extension.id)
  await expect(listed.locator('h4')).toHaveText(extension.name)
  await expect(listed.locator('.waits')).toHaveText('Waits for a restart')
  await expect(startOf(listed, 'now')).toHaveText('Not installed yet')
  await expect(startOf(listed, 'next')).toHaveText('Loads it')
}

/** What waits for the restart, in the server's words, and why the page can't make it. */
async function waitsForTheRestart(page: Page, service: Service): Promise<void> {
  // By their IDs, as the server lists what its next start does.
  const byId = [...EXTENSIONS].sort((one, other) => (one.id < other.id ? -1 : 1))
  await expect(restartPart(page).locator('[data-reason]')).toHaveText(
    byId.map((one) => `${one.id} ${one.version} is installed: it loads at the next start.`),
    { useInnerText: true },
  )
  const actions = (await read(service, 'power', 'actions')) as {
    actions: { action: string; unavailable: string | null }[]
  }
  const why = actions.actions.find((one) => one.action === 'restart_service')?.unavailable
  expect(why, 'a server in a console can’t be restarted from the app').toBeTruthy()
  await expect(restartPart(page).locator('[data-unavailable]')).toHaveText(
    `The service can’t be restarted from here: ${why}.`,
  )
}

/** The file that isn't a package, refused as it is uploaded, by its zip guard, saying why. */
async function refusedByItsGuard(page: Page, service: Service): Promise<void> {
  const refused = uploadPart(page).locator('.notice[data-guard]')
  await expect(refused).toHaveAttribute('data-guard', 'zip')
  await expect(refused).toContainText('The package wasn’t installed')
  await expect(refused).toContainText('the package is refused by its zip guard: ')
  const installed = (await read(service, 'extensions', 'installed')) as { id: string }[]
  expect(installed.map((one) => one.id).sort()).toEqual(EXTENSIONS.map((one) => one.id).sort())
}

/** The service stopped and started again where it runs, as the script restarts it. */
async function restartedWhereItRuns(service: Service): Promise<void> {
  await service.stop()
  await service.restart()
}

/** Every package listed, loaded at this start, nothing waiting. */
async function allLoaded(page: Page): Promise<void> {
  for (const extension of EXTENSIONS) {
    const listed = row(page, extension.id)
    await expect(startOf(listed, 'now')).toHaveText('Loaded', BACK)
    await expect(listed.locator('.waits')).toHaveCount(0)
  }
  await expect(restartPart(page)).toHaveCount(0)
}

/** The camera's role, as the service's status says it. */
async function cameraSaid(service: Service): Promise<unknown> {
  const said = (await read(service, 'status', 'status')) as {
    devices: { role: string; kind: string; level: string }[]
  }
  return said.devices.find((one) => one.role === 'camera') ?? 'no camera'
}

/** The library's camera made, healthy, and on View live, its test pattern moving. */
async function patternMoving(page: Page, service: Service): Promise<void> {
  await expect
    .poll(() => cameraSaid(service), BACK)
    .toMatchObject({ kind: CAMERA, level: 'healthy' })
  await shown(page, 'View')
  await live(page, 5, BACK)
  // The fakes' pattern moves a pixel a frame, with no noise: ten frames on, it has moved.
  const before = await signature(page)
  await live(page, 10)
  await expect.poll(async () => apart(await signature(page), before)).toBeGreaterThan(1)
}

/** The node the live view runs, as the part says and the service. */
async function nodeRuns(page: Page, service: Service): Promise<void> {
  await expect(livePart(page).locator('[data-live-node]')).toHaveText(
    `The live view runs ${NODE}, by ${THRESHOLD.id}: level 0.5.`,
  )
  expect(await read(service, 'preview', 'live_node')).toEqual({
    node: 'samples.threshold',
    parameters: { level: 0.5 },
  })
}

/** The live image showing the node at work: what is below its level, black, half the pattern. */
async function thresholded(page: Page, before: number): Promise<void> {
  expect(before, 'the pattern, before the node, all but black').toBeLessThan(0.2)
  await live(page, 3)
  await expect.poll(() => blackShare(page), BACK).toBeGreaterThan(Math.max(0.3, before + 0.2))
}

test('by pointer: the camera’s library and two extensions uploaded, loaded, its camera live, a Python node in the live view', async ({
  page,
  service,
}) => {
  test.setTimeout(RUN)
  const files = await madeWithTheKit(service)

  await test.step('4. Before its library is installed, the status says the camera’s role is empty, and why', async () => {
    await page.goto('/')
    await shown(page, 'View', FIRST_LOAD)
    await expect(indicator(page)).toHaveAttribute('data-level', 'degraded', FIRST_LOAD)
    await indicator(page).click()
    await cameraEmpty(statusDetails(page))
    await axe(page, '[role="dialog"]')
    await button(statusDetails(page), 'Close').click()
    await expect(statusDetails(page)).toBeHidden()
  })

  await test.step('4. Three packages, made with the kit, are uploaded in Settings › Extensions', async () => {
    await tabLink(page, 'Settings').click()
    await sectionLink(page, 'Extensions').click()
    await expect(chooser(page)).toBeEnabled(FIRST_LOAD)
    await expect(listedPart(page)).toContainText('No package is installed.')
    for (const [at, extension] of EXTENSIONS.entries()) {
      await chooser(page).setInputFiles(files[at] ?? '')
      await button(uploadPart(page), 'Install it').click()
      await installedForTheNextStart(page, extension)
    }
    await waitsForTheRestart(page, service)
    await axe(page)
  })

  await test.step('4. A package that is refused says why', async () => {
    await chooser(page).setInputFiles(NOT_A_PACKAGE)
    await button(uploadPart(page), 'Install it').click()
    await refusedByItsGuard(page, service)
    await axe(page)
  })

  await test.step('4. After the restart, all three are listed, loaded', async () => {
    await restartedWhereItRuns(service)
    await allLoaded(page)
  })

  await test.step('4. The View tab shows the library’s camera live, its test pattern moving', async () => {
    await tabLink(page, 'View').click()
    await patternMoving(page, service)
    await axe(page)
  })

  await test.step('4. The Python extension’s node, chosen for the live view, is seen working', async () => {
    await tabLink(page, 'Settings').click()
    await sectionLink(page, 'Extensions').click()
    // Below the packages listed: scrolled to, as a person would, it streams once it is seen.
    await smallImage(page).scrollIntoViewIfNeeded()
    await expect(smallImage(page)).toHaveAttribute('data-status', 'live', BACK)
    const before = await blackShare(page)
    await nodeChooser(page).click()
    await page.getByRole('option', { name: NODE, exact: true }).click()
    const parameters = livePart(page).getByRole('group', { name: 'Its parameters', exact: true })
    await expect(parameters.getByLabel('Level', { exact: true })).toHaveValue('0.5')
    await button(livePart(page), 'Use it').click()
    await nodeRuns(page, service)
    await thresholded(page, before)
    await axe(page)
    await tabLink(page, 'View').click()
    await shown(page, 'View')
    await thresholded(page, before)
  })
})

test('by keyboard alone: the camera’s library and two extensions uploaded, loaded, its camera live, a Python node in the live view', async ({
  page,
  service,
}) => {
  test.setTimeout(RUN)
  const files = await madeWithTheKit(service)

  await test.step('4. Before its library is installed, the status says the camera’s role is empty, and why', async () => {
    await page.goto('/')
    await shown(page, 'View', FIRST_LOAD)
    await expect(indicator(page)).toHaveAttribute('data-level', 'degraded', FIRST_LOAD)
    await tabTo(page, indicator(page))
    await page.keyboard.press('Enter')
    await cameraEmpty(statusDetails(page))
    await page.keyboard.press('Escape')
    await expect(statusDetails(page)).toBeHidden()
    await expect(indicator(page)).toBeFocused()
  })

  await test.step('4. Three packages, made with the kit, are uploaded in Settings › Extensions', async () => {
    await tabs(page, 6)
    await shown(page, 'Settings')
    await tabTo(page, sectionLink(page, 'Extensions'))
    await page.keyboard.press('Enter')
    await expect(chooser(page)).toBeEnabled(FIRST_LOAD)
    for (const [at, extension] of EXTENSIONS.entries()) {
      await tabTo(page, chooser(page), { back: at > 0 })
      // As Checkpoint A's: the chooser's interception is in place before the key is sent.
      const choosing = page.waitForEvent('filechooser')
      await expect(chooser(page)).toBeFocused()
      await page.keyboard.press('Enter')
      await (await choosing).setFiles(files[at] ?? '')
      await tabTo(page, button(uploadPart(page), 'Install it'))
      await page.keyboard.press('Enter')
      await installedForTheNextStart(page, extension)
    }
    await waitsForTheRestart(page, service)
  })

  await test.step('4. A package that is refused says why', async () => {
    await tabTo(page, chooser(page), { back: true })
    const choosing = page.waitForEvent('filechooser')
    await expect(chooser(page)).toBeFocused()
    await page.keyboard.press('Enter')
    await (await choosing).setFiles(NOT_A_PACKAGE)
    await tabTo(page, button(uploadPart(page), 'Install it'))
    await page.keyboard.press('Enter')
    await refusedByItsGuard(page, service)
  })

  await test.step('4. After the restart, all three are listed, loaded', async () => {
    await restartedWhereItRuns(service)
    await allLoaded(page)
  })

  await test.step('4. The Python extension’s node, chosen for the live view, is seen working', async () => {
    // Beside the field, the small image comes into view with it, and streams once it is seen.
    await tabTo(page, nodeChooser(page))
    await expect(smallImage(page)).toHaveAttribute('data-status', 'live', BACK)
    const before = await blackShare(page)
    await choose(page, NODE)
    const parameters = livePart(page).getByRole('group', { name: 'Its parameters', exact: true })
    await expect(parameters.getByLabel('Level', { exact: true })).toHaveValue('0.5')
    await tabTo(page, button(livePart(page), 'Use it'))
    await page.keyboard.press('Enter')
    await nodeRuns(page, service)
    await thresholded(page, before)
  })

  await test.step('4. The View tab shows the library’s camera live, its pattern through the node', async () => {
    // Out of the section's fields, whose keys are their own, to its pane; then up the rail.
    await tabTo(page, sectionLink(page, 'Extensions'), { back: true })
    await tabs(page, 6, true)
    await patternMoving(page, service)
    await thresholded(page, 0)
  })
})

for (const theme of THEMES) {
  test(`the camera’s role empty, in the status, looks as its baseline in the ${theme} theme`, async ({
    page,
    service,
  }) => {
    await expect.poll(() => cameraSaid(service), FIRST_LOAD).toMatchObject({ level: 'degraded' })
    await inTheme(page, theme)
    await page.goto('/')
    await shown(page, 'View', FIRST_LOAD)
    await expect(indicator(page)).toHaveAttribute('data-level', 'degraded', FIRST_LOAD)
    await indicator(page).click()
    const details = statusDetails(page)
    await cameraEmpty(details)
    await away(page)
    await expect(details).toHaveScreenshot(`status-camera-empty-${theme}.png`, {
      mask: [details.locator('.when')],
      stylePath: STATUS_LOOK,
    })
  })

  test(`Settings › Extensions, the three loaded and the node chosen, looks as its baseline in the ${theme} theme`, async ({
    page,
    service,
  }) => {
    test.setTimeout(RUN)
    for (const file of await madeWithTheKit(service)) await installed(service, file)
    await restartedWhereItRuns(service)
    await page.setViewportSize({ width: 1280, height: 1800 })
    await inTheme(page, theme)
    await page.goto('/#/settings/extensions')
    await allLoaded(page)
    await expect(row(page, DEVICES.id).locator('[data-provides="devices"] dd')).toHaveText(
      'example-camera, example-light, example-panics, example-stage',
    )
    await smallImage(page).scrollIntoViewIfNeeded()
    await expect(smallImage(page)).toHaveAttribute('data-status', 'live', BACK)
    await nodeChooser(page).click()
    await page.getByRole('option', { name: NODE, exact: true }).click()
    await button(livePart(page), 'Use it').click()
    await nodeRuns(page, service)
    await away(page)
    await expect(view(page)).toHaveScreenshot(`extensions-loaded-${theme}.png`, {
      mask: [page.locator('.live-image')],
    })
    await axe(page)
  })
}
