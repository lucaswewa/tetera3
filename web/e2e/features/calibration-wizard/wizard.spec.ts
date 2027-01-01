// The calibration wizard (P3.09), end to end, against the service: tetera-server with the
// simulated camera, stage and light (e2e/api/service.ts), through the dev server.
//
// - It calibrates a server that has nothing calibrated, every step by pointer, each run made on
//   the simulator, and what the server wrote read back; loaded again, it opens no more.
// - A server calibrated in part, seeded with what a server wrote, opens it by itself with the
//   task it needs alone, done by keyboard alone; started again, Settings › Calibration sets the
//   camera's exposure and gain again.
// - Settings › Calibration says each calibration's state from its record, and opens it again
//   with every task, each step then taken by keyboard alone, a run cancelled as it goes.
// - Escape asks before it closes, and what it closes on waits until the service next starts.
//   Closed by keyboard, by Finish or by its question, it gives the focus back to what opened it
//   (P4.12).
// - A run that fails says why; and it looks as its baselines in both themes, axe finding
//   nothing on the dialog and on each step.
//
// Every test's simulated stage ends 600 µm either side of its middle in x and 500 µm in y, its z
// reversed (seed.ts), as on the server whose records the seeds are. Every test's page lets the
// wizard open by itself, its storage saying so before it loads, but the one of Settings.
import AxeBuilder from '@axe-core/playwright'
import type { Locator, Page } from '@playwright/test'
import { fileURLToPath } from 'node:url'
import { API_PREFIX, expect, test } from '../../api/service.js'
import { SIMULATED_STAGE, invoke, keep, property, read, write, written } from './seed.js'

test.use({
  viewport: { width: 1280, height: 800 },
  locale: 'en-GB',
  timezoneId: 'UTC',
  serviceDevices: { camera: 'sim-camera', stage: 'sim-stage', illumination: 'sim-light' },
})

/**
 * How long a test may take before it fails: the bound of a failure, never a wait. Each seeds its
 * service, starting it again, and waits on runs on the simulator, which take seconds alone and
 * longer beside other work. The tests that calibrate whole are given longer.
 */
test.describe.configure({ timeout: 300_000 })

/**
 * The first wait after the page opens: the dev server may be transforming the app's modules for
 * the first time, and the service starting its devices, so it is never the tightest.
 */
const FIRST_LOAD = { timeout: 30_000 }

/**
 * How long a calibration's run may take before its test fails: the bound of a failure, never a
 * wait. On this laptop, alone, the range took 84 s, the camera's 20 s and its darks 9 s more,
 * and the mapping 30 s (P3.09's notes); the tests run two at a time, beside other work.
 */
const A_RUN = { timeout: 300_000 }

/** The stylesheet applied while a screenshot is taken: every live image hidden. */
const NO_LIVE_IMAGE = fileURLToPath(new URL('no-live-image.css', import.meta.url))

/** The calibrations, in the order the wizard and Settings › Calibration list them. */
const NAMES = ['The stage’s z direction', 'The stage’s range', 'The camera', 'Camera to stage']

/**
 * The app at `path`, in `theme`, kept before the page loads: the wizard let open by itself, as on
 * any browser that hasn't said `off`, unless `opens` is false.
 */
async function open(page: Page, path: string, { theme = 'light', opens = true } = {}) {
  await page.addInitScript(
    ([look, opens]) => {
      localStorage.setItem('tetera.look', look)
      if (opens) localStorage.setItem('tetera.calibration-wizard', 'on')
    },
    [JSON.stringify({ theme, accent: 'magenta' }), opens] as const,
  )
  await page.goto(path)
}

/** The wizard's dialog, at the step titled `title`. */
const wizard = (page: Page, title: string) => page.getByRole('dialog', { name: title, exact: true })

/** What axe finds on the page. */
async function axe(page: Page) {
  const results = await new AxeBuilder({ page }).analyze()
  expect(
    results.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target).join(', ')}`),
  ).toEqual([])
}

/** `target` given the focus by the keyboard alone: Tab until it has it. */
async function tabTo(page: Page, target: Locator) {
  await expect(target).toBeEnabled()
  for (let tabs = 0; ; tabs += 1) {
    if (await target.evaluate((element) => element.matches(':focus'))) return
    if (tabs === 40) throw new Error(`Tab didn’t reach ${target.toString()}`)
    await page.keyboard.press('Tab')
  }
}

/** `target` pressed by the keyboard alone: Tab until it has the focus, then Enter. */
async function press(page: Page, target: Locator) {
  await tabTo(page, target)
  await page.keyboard.press('Enter')
}

/**
 * Whether `page` asked `thing`'s socket for its event `event`, on a socket it opens from now on: it
 * follows the event, which the service tells over that socket (ADR-0022).
 */
function asksFor(page: Page, thing: string, event: string): () => boolean {
  let asked = false
  page.on('websocket', (socket) => {
    if (new URL(socket.url()).pathname !== `${API_PREFIX}/${thing}/ws`) return
    socket.on('framesent', ({ payload }) => {
      if (typeof payload !== 'string') return
      const message = JSON.parse(payload) as { messageType?: unknown; data?: unknown }
      const names = typeof message.data === 'object' && message.data !== null ? message.data : {}
      if (message.messageType === 'addEventSubscription' && event in names) asked = true
    })
  })
  return () => asked
}

/** The current version of the calibration set the server keeps, as its record says. */
interface Version {
  readonly darks: readonly unknown[]
  readonly flat: { readonly dark: unknown } | null
}

/** The current version of the server's only calibration set. */
async function currentSet(service: Parameters<typeof read>[0]): Promise<Version | undefined> {
  const sets = (await read(service, 'calibration.sets'))?.values.sets as
    { versions: Version[] }[] | undefined
  return sets?.[0]?.versions.at(-1)
}

test('calibrates a server that has nothing calibrated, by pointer, and opens no more', async ({
  page,
  service,
}) => {
  test.setTimeout(900_000)
  await keep(service, [SIMULATED_STAGE])
  await open(page, '/')

  const welcome = wizard(page, 'Welcome to your microscope')
  await expect(welcome).toBeVisible(FIRST_LOAD)
  await expect(welcome.locator('.tasks .name')).toHaveText(NAMES)
  await expect(welcome).toContainText('Step 1 of 6.')
  await axe(page)
  await welcome.getByRole('button', { name: 'Start' }).click()

  // The z direction: a move up, the user's word, z turned where it went down.
  const z = wizard(page, 'Calibration: the stage’s z direction')
  await expect(z).toContainText('Step 2 of 6.')
  await axe(page)
  await z.getByRole('button', { name: 'Move z up' }).click()
  const question = z.getByRole('group', { name: 'Which way did the stage go?' })
  await expect(question).toBeVisible(A_RUN)
  await expect(z).toContainText(
    'On the simulator, which can’t be watched, its carriage went down by 100 µm.',
  )
  await axe(page)
  await question.getByRole('button', { name: 'Down' }).click()
  await expect(z).toContainText('Confirming the z direction: done', A_RUN)
  await expect(z).toContainText('the stage’s z is inverted now: a move up goes up.')
  await expect(z).toContainText('A move up went down.')
  await expect(z).toContainText('The stage’s z is inverted.')
  expect(await property(service, 'stage', 'axis_inverted')).toEqual({ x: false, y: false, z: true })
  await z.getByRole('button', { name: 'Next' }).click()

  // The range: each end found by the image, the stage recentred and zeroed there.
  const range = wizard(page, 'Calibration: the stage’s range')
  await axe(page)
  await range.getByRole('button', { name: 'Measure the range' }).click()
  await expect(
    range.getByRole('progressbar', { name: 'The stage’s range: how far it has got' }),
  ).toBeVisible()
  await expect(range.getByRole('status')).toContainText('Finding each end of x and y…')
  await expect(range).toContainText('Measuring the range: done', A_RUN)
  // What the run said, and what the step did then, each a sentence (P4.12).
  await expect(range).toContainText(/ µm\. The zero is set at the middle\./)
  await expect(range).toContainText('x: from −600 µm to 600 µm; 1200 µm of travel.')
  await expect(range).toContainText('y: from −500 µm to 500 µm; 1000 µm of travel.')
  await range.getByRole('button', { name: 'Next' }).click()

  // The camera: an empty slide, then its darks with the light off, and on again after.
  const camera = wizard(page, 'Calibration: the camera')
  await axe(page)
  const off = camera.getByRole('button', { name: 'Take the specimen off' })
  await off.click()
  await expect(off).toBeHidden(A_RUN)
  await camera.getByRole('button', { name: 'Calibrate the camera' }).click()
  await expect(camera).toContainText('Calibrating the camera: done', A_RUN)
  await expect(camera).toContainText(/Exposure \d+\.\d\d ms, gain \d+\.\d\d\./)
  await expect(camera).toContainText('One master dark.')
  await expect(camera).toContainText('The flat applies, with its dark.')
  expect(await property(service, 'illumination', 'led_on')).toBe(true)
  await camera.getByRole('button', { name: 'Next' }).click()

  // The mapping: the specimen back, focused, and the image followed as the stage moves.
  const mapping = wizard(page, 'Calibration: camera to stage')
  await axe(page)
  const back = mapping.getByRole('button', { name: 'Put the specimen back' })
  await back.click()
  await expect(back).toBeHidden(A_RUN)
  await mapping.getByRole('button', { name: 'Autofocus' }).click()
  await expect(mapping).toContainText('Autofocus: done', A_RUN)
  await mapping.getByRole('button', { name: 'Map the camera to the stage' }).click()
  await expect(mapping).toContainText('Mapping the camera to the stage: done', A_RUN)
  await expect(mapping).toContainText(/A pixel is 0\.2\d\d µm on the stage\./)
  await mapping.getByRole('button', { name: 'Next' }).click()

  const done = wizard(page, 'Calibration: what was found')
  await expect(done.getByRole('heading', { level: 3 })).toHaveText(NAMES)
  await expect(done.locator('.state')).toHaveText(NAMES.map(() => /^Calibrated:/))
  await axe(page)
  await done.getByRole('button', { name: 'Finish' }).click()
  await expect(page.getByRole('dialog')).toHaveCount(0)

  // What the server wrote: each record, read as the app reads it.
  const stage = (await read(service, 'calibration.stage'))?.values
  expect(stage?.z_direction).toMatchObject({ seen: 'down', was_inverted: false, inverted: true })
  const measured = stage?.range as { x: { travel_um: number }; y: { travel_um: number } }
  expect(Math.abs(measured.x.travel_um - 1200)).toBeLessThan(1)
  expect(Math.abs(measured.y.travel_um - 1000)).toBeLessThan(1)
  const mapped = (await read(service, 'calibration.camera_stage_mapping'))?.values
  expect(Math.abs((mapped?.geometry as { pixel_um: number }).pixel_um - 0.24)).toBeLessThan(0.01)
  const version = await currentSet(service)
  expect(version?.darks).toHaveLength(1)
  expect(version?.flat?.dark).not.toBeNull()

  // Loaded again, every calibration made: it opens no more.
  await page.goto('/#/settings/calibration')
  await page.reload()
  const entries = page.locator('.settings-tab .section .entry')
  await expect(entries.and(page.locator('[data-need="done"]'))).toHaveCount(4, FIRST_LOAD)
  await expect(page.getByRole('dialog')).toHaveCount(0)
})

test('a server calibrated in part opens it with what it needs alone, done by keyboard alone', async ({
  page,
  service,
}) => {
  test.setTimeout(600_000)
  await keep(service, [
    SIMULATED_STAGE,
    await written('stage'),
    await written('calibration.stage'),
    await written('calibration.camera_stage_mapping'),
  ])
  await open(page, '/')

  const welcome = wizard(page, 'Welcome to your microscope')
  await expect(welcome).toBeVisible(FIRST_LOAD)
  await expect(welcome.locator('.tasks .name')).toHaveText(['The camera'])
  await expect(welcome).toContainText('The camera isn’t calibrated yet.')
  await expect(welcome).toContainText('Step 1 of 3.')
  await press(page, welcome.getByRole('button', { name: 'Start' }))

  const camera = wizard(page, 'Calibration: the camera')
  const off = camera.getByRole('button', { name: 'Take the specimen off' })
  await press(page, off)
  await expect(off).toBeHidden(A_RUN)
  await press(page, camera.getByRole('button', { name: 'Calibrate the camera' }))
  await expect(camera).toContainText('Calibrating the camera: done', A_RUN)
  await expect(camera).toContainText('The flat applies, with its dark.')
  expect(await property(service, 'illumination', 'led_on')).toBe(true)

  // What the server wrote, as the wizard showed it.
  const kept = (await read(service, 'calibration.camera'))?.values as {
    exposure: { exposure: number; gain: number }
    steps: { workflow: string; outcome: string }[]
  }
  expect(kept.steps.map((step) => [step.workflow, step.outcome])).toEqual([
    ['white_balance', 'ran'],
    ['flat', 'ran'],
    ['background_detection', 'ran'],
  ])
  await expect(camera).toContainText(`Exposure ${kept.exposure.exposure.toFixed(2)} ms`)
  expect((await currentSet(service))?.darks).toHaveLength(1)

  await press(page, camera.getByRole('button', { name: 'Next' }))
  const done = wizard(page, 'Calibration: what was found')
  await expect(done.getByRole('heading', { level: 3 })).toHaveText(['The camera'])
  await expect(done.locator('.state')).toHaveText([/^Calibrated:/])
  await press(page, done.getByRole('button', { name: 'Finish' }))
  await expect(page.getByRole('dialog')).toHaveCount(0)

  // The service started again: the camera's exposure and gain weren't kept, and Settings ›
  // Calibration sets them again, on the user's word, every calibration made. The page is kept
  // across the restart: it makes contact again, reading the Things' descriptions anew and the
  // camera's configuration after them, and follows the camera's events again over its socket.
  // While it followed them by a stream, it couldn't be kept, and was loaded anew: through the
  // dev server, the stream outlived the stopped service, open and silent, so the page waited on
  // it and never followed the camera's events again (P3.15's notes say why). The dev server
  // closes a socket as its service stops, and the page opens it again. What the page reads and
  // asks for is watched from before the service stops: it makes contact by itself, perhaps
  // before the restart returns.
  const descriptions = `${API_PREFIX}/thing_descriptions/`
  const config = `${API_PREFIX}/camera/config`
  const answered: string[] = []
  page.on('response', (r) => {
    const path = new URL(r.url()).pathname
    if (r.ok() && (path === descriptions || path === config)) answered.push(path)
  })
  /** Whether the camera's configuration was read once the descriptions were read anew. */
  const contacted = () => {
    const at = answered.indexOf(descriptions)
    return at >= 0 && answered.includes(config, at + 1)
  }
  const listening = asksFor(page, 'camera', 'configured')
  await service.stop()
  await service.restart()
  await page.goto('/#/settings/calibration')
  const entry = page.locator('.settings-tab .section .entry').nth(2)
  await expect(entry.locator('.state')).toHaveText(/^Calibrated on /, FIRST_LOAD)
  const settled = `${kept.exposure.exposure.toFixed(2)} ms at a gain of ${kept.exposure.gain.toFixed(2)}`
  await expect(entry).toContainText(`its calibration settled on ${settled}.`)
  // The camera's exposure set from elsewhere, as another client sets it: the section follows
  // what the camera applies, as its `configured` tells it, without a reading. (Its mode can't
  // be written here: the service answers 409, its global lock busy.)
  await expect.poll(listening, FIRST_LOAD).toBe(true)
  await expect.poll(contacted, FIRST_LOAD).toBe(true)
  let reads = 0
  page.on('request', (r) => {
    if (r.url().endsWith('/api/v1/camera/config')) reads += 1
  })
  await write(service, 'camera', 'exposure', 12)
  await expect(entry).toContainText('The camera is set to 12.00 ms at a gain of 1.00 now;')
  await press(page, entry.getByRole('button', { name: 'Set them again' }))
  await expect
    .poll(() => property(service, 'camera', 'exposure'))
    .toBeCloseTo(kept.exposure.exposure, 2)
  await expect(entry.locator('.settled')).toHaveCount(0)
  expect(reads).toBe(0)
  await expect(page.getByRole('dialog')).toHaveCount(0)
})

test('Settings › Calibration says each calibration’s state, and opens it again with every task', async ({
  page,
  service,
}) => {
  test.setTimeout(600_000)
  // Every record but the calibration set's, whose darks and flat are files a seed can't keep.
  await keep(service, [
    SIMULATED_STAGE,
    await written('stage'),
    await written('calibration.stage'),
    await written('calibration.camera'),
    await written('calibration.background'),
    await written('calibration.camera_stage_mapping'),
  ])
  await open(page, '/#/settings/calibration', { opens: false })
  const section = page.locator('.settings-tab .section')
  const entries = section.locator('.entry')
  await expect(entries).toHaveCount(4, FIRST_LOAD)
  await expect(entries.getByRole('heading', { level: 3 })).toHaveText(NAMES)
  await expect(entries.locator('.state')).toHaveText([
    'Calibrated on 29 Dec 2026, 21:36.',
    'Calibrated on 29 Dec 2026, 21:37.',
    'Not calibrated: No flat is taken for the camera as it was calibrated.',
    'Calibrated on 29 Dec 2026, 21:39.',
  ])
  await expect(entries.nth(1)).toContainText('x: from −600 µm to 600 µm; 1200 µm of travel.')
  await expect(entries.nth(3)).toContainText('A pixel is 0.240 µm on the stage.')
  // Its camera's calibration not made whole, nothing is offered to set again.
  await expect(entries.nth(2).getByRole('button', { name: 'Set them again' })).toHaveCount(0)
  await axe(page)

  await press(page, section.getByRole('button', { name: 'Calibrate…' }))
  const welcome = wizard(page, 'Calibrate the microscope')
  await expect(welcome).toBeVisible()
  await expect(welcome).toContainText('every calibration again, in order:')
  await expect(welcome.locator('.tasks .name')).toHaveText(NAMES)
  await expect(welcome).toContainText('Step 1 of 6.')

  // Escape asks before it closes.
  await page.keyboard.press('Escape')
  const asking = wizard(page, 'Close the calibration wizard?')
  await expect(asking).toBeVisible()
  await axe(page)
  await press(page, asking.getByRole('button', { name: 'Keep calibrating' }))
  await expect(asking).toBeHidden()

  // Each step, by keyboard alone. z, its direction confirmed already, is turned: a move up goes up.
  await press(page, welcome.getByRole('button', { name: 'Start' }))
  const z = wizard(page, 'Calibration: the stage’s z direction')
  await press(page, z.getByRole('button', { name: 'Move z up again' }))
  const question = z.getByRole('group', { name: 'Which way did the stage go?' })
  await expect(z).toContainText('its carriage went up by 100 µm.', A_RUN)
  await press(page, question.getByRole('button', { name: 'Up' }))
  await expect(z).toContainText('Confirming the z direction: done', A_RUN)
  await expect(z).toContainText('The stage’s z is inverted.')
  await press(page, z.getByRole('button', { name: 'Next' }))

  // The range, measured again, and cancelled as it goes.
  const range = wizard(page, 'Calibration: the stage’s range')
  await press(page, range.getByRole('button', { name: 'Measure the range again' }))
  await expect(
    range.getByRole('progressbar', { name: 'The stage’s range: how far it has got' }),
  ).toBeVisible()
  await press(page, range.getByRole('button', { name: 'Cancel' }))
  await expect(range).toContainText('Measuring the range: cancelled', A_RUN)
  await press(page, range.getByRole('button', { name: 'Next' }))

  await press(page, wizard(page, 'Calibration: the camera').getByRole('button', { name: 'Skip' }))

  // The mapping: focused by `a`, then mapped again.
  const mapping = wizard(page, 'Calibration: camera to stage')
  const map = mapping.getByRole('button', { name: 'Map it again' })
  await tabTo(page, map)
  await page.keyboard.press('a')
  await expect(mapping).toContainText('Autofocus: done', A_RUN)
  await press(page, map)
  await expect(mapping).toContainText('Mapping the camera to the stage: done', A_RUN)
  await press(page, mapping.getByRole('button', { name: 'Next' }))

  const done = wizard(page, 'Calibration: what was found')
  await expect(done.locator('.state')).toHaveText([
    'Calibrated:',
    'Calibrated:',
    'Not calibrated: No flat is taken for the camera as it was calibrated.',
    'Calibrated:',
  ])
  await press(page, done.getByRole('button', { name: 'Finish' }))
  await expect(page.getByRole('dialog')).toHaveCount(0)
  // Closed by keyboard, by Finish or by its question, it gives the focus back (P4.12).
  const calibrate = section.getByRole('button', { name: 'Calibrate…' })
  await expect(calibrate).toBeFocused()
  await press(page, calibrate)
  await expect(wizard(page, 'Calibrate the microscope')).toBeVisible()
  await page.keyboard.press('Escape')
  const closing = wizard(page, 'Close the calibration wizard?')
  await press(page, closing.getByRole('button', { name: 'Close the wizard' }))
  await expect(page.getByRole('dialog')).toHaveCount(0)
  await expect(calibrate).toBeFocused()
})

test('closing it, Escape asks first, and it closes where the user says so', async ({
  page,
  service,
}) => {
  await keep(service, [SIMULATED_STAGE])
  await open(page, '/')
  const welcome = wizard(page, 'Welcome to your microscope')
  await expect(welcome).toBeVisible(FIRST_LOAD)
  await page.keyboard.press('Escape')
  const asking = wizard(page, 'Close the calibration wizard?')
  await press(page, asking.getByRole('button', { name: 'Close the wizard' }))
  await expect(page.getByRole('dialog')).toHaveCount(0)
  // Put off until the service next starts, as this browser keeps it.
  const putOff = () =>
    page.evaluate(() => localStorage.getItem('tetera.calibration-wizard.put-off'))
  const started = await property(service, 'system', 'started')
  expect(JSON.parse((await putOff()) ?? 'null')).toEqual({
    started,
    tasks: ['z-direction', 'range', 'camera', 'mapping'],
  })
  // Loaded again in the same start, it stays closed: Settings › Calibration shows the records
  // read, every calibration still to make.
  await page.goto('/#/settings/calibration')
  await page.reload()
  const entries = page.locator('.settings-tab .section .entry[data-need="missing"]')
  await expect(entries).toHaveCount(4, FIRST_LOAD)
  await expect(page.getByRole('dialog')).toHaveCount(0)
})

test('a run that fails says why, and the step offers it again', async ({ page, service }) => {
  await keep(service, [
    SIMULATED_STAGE,
    await written('stage'),
    await written('calibration.stage'),
    await written('calibration.camera'),
    await written('calibration.background'),
  ])
  // The specimen off, as the camera's calibration left it.
  await invoke(service, 'simulation', 'remove_sample')
  await open(page, '/')
  const welcome = wizard(page, 'Welcome to your microscope')
  await expect(welcome).toBeVisible(FIRST_LOAD)
  await expect(welcome.locator('.tasks .name')).toHaveText(['The camera', 'Camera to stage'])
  await welcome.getByRole('button', { name: 'Start' }).click()
  await wizard(page, 'Calibration: the camera').getByRole('button', { name: 'Skip' }).click()

  const mapping = wizard(page, 'Calibration: camera to stage')
  await expect(mapping.getByRole('button', { name: 'Put the specimen back' })).toBeVisible()
  // Focused by `a`, on an empty slide.
  await mapping.getByRole('button', { name: 'Map the camera to the stage' }).focus()
  await page.keyboard.press('a')
  const said = mapping.getByRole('alert')
  await expect(said).toContainText('Autofocus failed', A_RUN)
  await expect(said).toContainText('nothing to focus on')
  await mapping.getByRole('button', { name: 'Map the camera to the stage' }).click()
  await expect(said).toContainText('Mapping the camera to the stage failed', A_RUN)
  await expect(said).toContainText('the image has too little detail to follow')
  await axe(page)
  await expect(mapping.getByRole('button', { name: 'Map the camera to the stage' })).toBeEnabled()
  await expect(mapping.getByRole('button', { name: 'Skip' })).toBeEnabled()
  expect(await read(service, 'calibration.camera_stage_mapping')).toBeNull()
})

for (const theme of ['light', 'dark'] as const) {
  test(`the wizard looks as its baselines in the ${theme} theme`, async ({ page, service }) => {
    await keep(service, [
      SIMULATED_STAGE,
      await written('stage'),
      await written('calibration.stage'),
      await written('calibration.camera_stage_mapping'),
    ])
    await open(page, '/', { theme })
    const welcome = wizard(page, 'Welcome to your microscope')
    await expect(welcome).toBeVisible(FIRST_LOAD)
    await page.mouse.move(0, 0)
    await expect(welcome).toHaveScreenshot(`welcome-${theme}.png`, { stylePath: NO_LIVE_IMAGE })
    await welcome.getByRole('button', { name: 'Start' }).click()

    const camera = wizard(page, 'Calibration: the camera')
    await expect(camera.getByRole('button', { name: 'Take the specimen off' })).toBeVisible()
    await page.mouse.move(0, 0)
    await expect(camera).toHaveScreenshot(`camera-${theme}.png`, { stylePath: NO_LIVE_IMAGE })

    await page.keyboard.press('Escape')
    const asking = wizard(page, 'Close the calibration wizard?')
    await expect(asking).toBeVisible()
    await expect(asking).toHaveScreenshot(`close-${theme}.png`, { stylePath: NO_LIVE_IMAGE })
  })
}
