// Checkpoint B's first two steps (P2.19), the same for each camera, by pointer and by keyboard:
// the View tab shows the camera live; on Control its exposure changes and the image follows; a
// capture appears in the Gallery. "The image follows" is what every camera can show alike: the
// frames the page is sent after the change were each exposed for the new exposure, as their
// headers say, from the camera's own record of what it applied (P2.03); and a real camera's
// image brightens or darkens with it. pylon's emulator and Vimba X's simulator draw test
// patterns, the same at any exposure. Each wait is for what the page shows, or for what the
// service says, never for a time.
import type { Locator, Page } from '@playwright/test'
import {
  CHANGE,
  FIRST_LOAD,
  RUN,
  THEMES,
  USE,
  asCardWrites,
  away,
  axe,
  brightnessOf,
  button,
  capturedName,
  devicesOf,
  expect,
  field,
  fitted,
  framesFollow,
  heard,
  inTheme,
  live,
  liveImage,
  part,
  read,
  shown,
  tabLink,
  tabTo,
  tabs,
  test,
  view,
  withEnvironment,
  type Arrival,
  type DeviceSettings,
  type Service,
} from './harness.js'

/** How a run goes from step to step: by pointer, or by keyboard alone. */
export type Way = 'pointer' | 'keyboard'

/** A camera of the checkpoint's, as its step starts it (cameras.ts). */
export interface Camera {
  /** What the step calls it, as its tests are titled. */
  readonly name: string
  /** Its name in its baselines' files. */
  readonly slug: string
  /** The configuration in configs/ the step starts the server with. */
  readonly config: string
  /** Its device's settings, written before the camera is made. */
  readonly settings: DeviceSettings
  /**
   * The exposure to change to, ms, from the one the camera has, ms, and how bright the live
   * image is at it, 0 to 255.
   */
  readonly next: (exposure: number, brightness: number) => number
  /** Whether its image brightens with its exposure, as a real camera's does. */
  readonly brightens: boolean
  /** Why its tests are skipped, if they are: its device's variable isn't set. */
  readonly skip: string | undefined
  /** What the service's environment needs for it, such as `PYLON_CAMEMU`. */
  readonly environment?: Readonly<Record<string, string>>
}

/** The stage the configuration names, for the service the step starts before its camera. */
export function stageOf(config: string): Record<string, string> {
  const { camera, ...others } = devicesOf(config)
  expect(camera, `configs/${config} names a camera`).toBeDefined()
  return others
}

/**
 * The step's service, started with its configuration's stage alone, given the camera: its
 * settings written, then the camera named and made, at the start.
 */
export async function withCamera(service: Service, camera: Camera): Promise<void> {
  const kind = devicesOf(camera.config).camera ?? ''
  await fitted(service, 'camera', kind, camera.settings)
  await expect
    .poll(async () => {
      const said = (await read(service, 'status', 'status')) as {
        devices: { role: string; kind: string; level: string; reasons: string[] }[]
      }
      const made = said.devices.find((one) => one.role === 'camera')
      return made ?? 'no camera'
    }, FIRST_LOAD)
    .toMatchObject({ role: 'camera', kind, level: 'healthy', reasons: [] })
}

/**
 * The describe block's tests given `camera`: skipped unless its variable is set, on a service
 * with its configuration's stage, in the environment it needs.
 */
export function forCamera(camera: Camera): void {
  test.skip(camera.skip !== undefined, camera.skip)
  test.use({ ...USE, serviceDevices: stageOf(camera.config) })
  let restore = () => {}
  test.beforeAll(() => {
    restore = withEnvironment(camera.environment ?? {})
  })
  test.afterAll(() => restore())
}

/** The Control tab's exposure, in its Camera part. */
export const exposureField = (page: Page) =>
  part(page, 'Camera').getByLabel('Exposure', { exact: true })

/** The app open on View, at its root, with the camera live: its frames coming, their rate said. */
export async function viewIsLive(page: Page): Promise<void> {
  await expect(page).toHaveURL(/#\/view$/, FIRST_LOAD)
  await shown(page, 'View', FIRST_LOAD)
  await live(page, 5, FIRST_LOAD)
  await expect(liveImage(page)).toHaveAttribute('data-source', 'socket')
  await expect(liveImage(page).locator('.rate')).toHaveText(/^Frame rate: (?!0 )\d+(\.\d)? fps$/)
}

/** Control shown, its live image live, and the camera's exposure there to set. */
export async function controlShown(page: Page): Promise<void> {
  await shown(page, 'Control')
  await expect(exposureField(page)).toBeEditable(FIRST_LOAD)
  await live(page, 3)
}

/** The exposure the camera says it has, ms. */
export async function exposureOfCamera(service: Service): Promise<number> {
  return Number(await read(service, 'camera', 'exposure'))
}

/**
 * The exposure changed on Control, by pointer or by keyboard, to what `camera` changes it to;
 * then the camera has it, to its own step, its frames follow it, and a real camera's brightness
 * moves with it. What the camera applied, ms.
 */
export async function exposureChanged(
  page: Page,
  service: Service,
  frames: readonly Arrival[],
  camera: Camera,
  way: Way,
): Promise<number> {
  const before = await exposureOfCamera(service)
  const bright = await brightnessOf(page)
  if (camera.brightens) {
    const lit = 'the camera sees a lit view, unsaturated, as the script asks: point it at the room'
    expect(bright, lit).toBeGreaterThanOrEqual(3)
    expect(bright, lit).toBeLessThanOrEqual(252)
  }
  // To a tenth of a millisecond, which every camera's step divides.
  const target = Number(camera.next(before, bright).toFixed(1))
  expect(target, 'another exposure than the camera has').not.toBe(before)
  const exposure = exposureField(page)
  if (way === 'pointer') {
    await exposure.fill(String(target))
    await exposure.press('Enter')
  } else {
    await tabTo(page, exposure)
    await page.keyboard.press('Control+A')
    await page.keyboard.type(String(target))
    await page.keyboard.press('Enter')
  }
  // A camera takes an exposure to its own step: within 2 % of what was asked.
  let applied = before
  await expect
    .poll(async () => {
      applied = await exposureOfCamera(service)
      return Math.abs(applied - target) <= Math.max(0.01, 0.02 * target) ? 'taken' : applied
    }, CHANGE)
    .toBe('taken')
  await framesFollow(frames, applied)
  await live(page, 3)
  if (camera.brightens) {
    // A quarter, or four times, the light: the image's mean moves by a tenth at the least.
    const margin = Math.max(3, 0.1 * bright)
    await expect
      .poll(async () => {
        const now = await brightnessOf(page)
        const moved = target > before ? now - bright : bright - now
        return moved > margin ? 'followed' : `${bright.toFixed(1)} then ${now.toFixed(1)}`
      }, CHANGE)
      .toBe('followed')
  }
  return applied
}

/** The Gallery's card of the dataset `name`. */
export const cardOf = (page: Page, name: string) =>
  page.getByRole('list', { name: 'Datasets' }).getByRole('article', { name, exact: true })

/**
 * A capture taken on Control, by pointer or by keyboard; then the Gallery, by the rail, shows its
 * card, a capture of the camera's size taken at `exposure` ms. Its card.
 */
export async function captured(page: Page, exposure: number, way: Way): Promise<Locator> {
  const capture = button(part(page, 'Capture'), 'Capture')
  if (way === 'pointer') await capture.click()
  else {
    await tabTo(page, capture)
    await page.keyboard.press('Enter')
  }
  const name = await capturedName(page)
  if (way === 'pointer') await tabLink(page, 'Gallery').click()
  else await tabs(page, 3)
  await shown(page, 'Gallery')
  const kept = cardOf(page, name)
  await expect(kept).toBeVisible(CHANGE)
  await expect(kept.getByText('Capture', { exact: true })).toBeVisible()
  await expect(field(kept, 'Size')).toHaveText(/^\d+ × \d+ px$/)
  await expect(field(kept, 'Exposure')).toHaveText(`${asCardWrites(exposure)} ms`)
  return kept
}

/** The capture `kept` opened in the viewer, by pointer or keyboard, its picture loaded, and shut. */
export async function viewedAndShut(
  page: Page,
  kept: Locator,
  way: Way,
  look?: (viewer: Locator) => Promise<void>,
): Promise<void> {
  const name = ((await kept.getByRole('heading', { level: 2 }).textContent()) ?? '').trim()
  const opener = button(kept, `View ${name}`)
  if (way === 'pointer') await opener.click()
  else {
    await tabTo(page, opener)
    await page.keyboard.press('Enter')
  }
  const viewer = page.getByRole('dialog', { name })
  const picture = viewer.getByRole('img', { name, exact: true })
  await expect(picture).toBeVisible(CHANGE)
  await expect
    .poll(
      () => picture.evaluate((i) => (i as unknown as { naturalWidth: number }).naturalWidth),
      CHANGE,
    )
    .toBeGreaterThan(0)
  if (look !== undefined) await look(viewer)
  if (way === 'pointer') await button(viewer, 'Close the viewer').click()
  else await page.keyboard.press('Escape')
  await expect(viewer).toHaveCount(0)
  if (way === 'keyboard') await expect(opener).toBeFocused()
}

/**
 * The tests of a camera's step, `step` of the checkpoint's: by pointer, by keyboard alone, and
 * Control's look with the camera in each theme, the live image masked. Each runs on a service of
 * its own, one after another, as a file's tests do: so the camera is opened by one process at a
 * time (plan §7.4).
 */
export function cameraStep(step: number, camera: Camera) {
  test.describe(`step ${step}, ${camera.name}`, () => {
    forCamera(camera)

    for (const way of ['pointer', 'keyboard'] as const) {
      test(`by ${way}: live on View, its exposure changed on Control and followed, and a capture in the Gallery`, async ({
        page,
        service,
      }) => {
        test.setTimeout(RUN)
        await withCamera(service, camera)
        const frames = heard(page)
        await test.step(`${step}. The app opens on View, with ${camera.name} live`, async () => {
          await page.goto('/')
          await viewIsLive(page)
          if (way === 'pointer') await axe(page)
        })
        let exposure = 0
        await test.step(`${step}. On Control, its exposure changes, and the image follows`, async () => {
          if (way === 'pointer') await tabLink(page, 'Control').click()
          else await tabs(page, 1)
          await controlShown(page)
          if (way === 'pointer') await axe(page)
          exposure = await exposureChanged(page, service, frames, camera, way)
        })
        await test.step(`${step}. A capture appears in the Gallery`, async () => {
          const kept = await captured(page, exposure, way)
          if (way === 'pointer') await axe(page)
          await viewedAndShut(page, kept, way, async () => {
            if (way === 'pointer') await axe(page, '[role="dialog"]')
          })
        })
      })
    }

    for (const theme of THEMES) {
      test(`Control with ${camera.name} looks as its baseline in the ${theme} theme`, async ({
        page,
        service,
      }) => {
        await withCamera(service, camera)
        await inTheme(page, theme)
        await page.goto('/#/control')
        await controlShown(page)
        await away(page)
        await expect(view(page)).toHaveScreenshot(`control-${camera.slug}-${theme}.png`, {
          mask: [page.locator('.live-image')],
        })
        await axe(page)
      })
    }
  })
}
