// Checkpoint C's harness (P3.11): what its runs share, by pointer and by keyboard, beside
// Checkpoint A's (P1.30) and B's (P2.19), whose helpers it takes as they are, and the helpers of
// the phases whose features it goes through: P3.09's wizard, P3.10's Control and P3.12's
// Settings. Each run starts the server as e2e/api/service.ts does, with the devices
// configs/checkpoint-c.toml names, and the conditions configs/checkpoint-c/ keeps for them,
// written to its settings store as the script copies them there, the service stopped meanwhile
// and started again (P3.12's `seedSettings`). What the calibrations found is judged against the
// simulator's truths, the `simulation` Thing's (P3.08): where the carriage truly is, how the
// image truly lies on the stage, where the slide's focus truly is. The live view's evenness and
// colour are judged from the preview's frames, `grab_jpeg`'s, each exposed after it was asked
// for, as P3.06's and P3.07's tests judge them. Each wait is for what the page shows, or for
// what the service says, never for a time: a bound is where a test fails rather than hangs.
import { existsSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import type { Locator, Page } from '@playwright/test'
import { API_PREFIX, expect, test, type Service } from '../api/service.js'
import {
  CHANGE,
  ended,
  invoke,
  read,
  tabTo,
  write,
  type Invocation,
} from '../checkpoint-a/checkpoint.js'
import { CONFIGS, axe, devicesOf, type Theme } from '../checkpoint-b/harness.js'
import { seedSettings, type SeededSetting } from '../features/calibrations/kit.js'

export { CHANGE, axe, ended, invoke, read, tabTo, write, type Invocation, type Theme }

/**
 * The stylesheet applied while a screenshot is taken: every live image hidden, as its frames
 * change from one moment to the next, and the calibrations' findings, as their numbers do from one
 * run to the next.
 */
export const LOOKS = fileURLToPath(new URL('looks.css', import.meta.url))

/** The checkpoint's configuration, in configs/, and its devices, by role. */
export const CONFIG = 'checkpoint-c.toml'
export const DEVICES = devicesOf(CONFIG)

/**
 * The conditions: each device's own settings, as the settings store keeps them, from
 * configs/checkpoint-c/, where the script copies them from (P3.11's notes say why each).
 */
export const CONDITIONS: readonly SeededSetting[] = Object.values(DEVICES).flatMap((kind) => {
  const file = join(CONFIGS, 'checkpoint-c', `device.${kind}.json`)
  if (!existsSync(file)) return []
  const kept = JSON.parse(readFileSync(file, 'utf8')) as Omit<SeededSetting, 'owner'>
  return [{ owner: `device.${kind}`, version: kept.version, values: kept.values }]
})

/** The service given the checkpoint's conditions, stopped meanwhile and started again. */
export async function conditioned(service: Service): Promise<void> {
  expect(CONDITIONS.map((c) => c.owner).sort()).toEqual(['device.sim-camera', 'device.sim-stage'])
  await seedSettings(service, CONDITIONS)
}

/**
 * The first wait after the page opens: the dev server may be transforming the app's modules for
 * the first time, and the service starting its devices, so it is never the tightest.
 */
export const FIRST_LOAD = { timeout: 60_000 }

/**
 * How long a calibration's run, autofocus's or a stack's may take before its test fails: the
 * bound of a failure, never a wait. Alone on this laptop the longest, the range of motion, took
 * 64 to 68 s through the API (P3.11's notes); the server renders each frame on the CPU, a second
 * or more beside a gate's build, and the end-to-end tests run beside other work.
 */
export const A_RUN = { timeout: 600_000 }

/** How long a move of the stage may take, at most. */
export const MOVING = { timeout: 60_000 }

/**
 * How long one action may wait for what it acts on, a click or a key: a bound of failure, past a
 * loaded machine's slowest, so that an action on what isn't there fails rather than waits out the
 * whole run.
 */
export const ACTION = 60_000

/**
 * How long a whole run may take, its four steps and the rest: the bound of its failure, four times
 * a run's on the laptop alone (P3.11's notes).
 */
export const WHOLE_RUN = 3_600_000

/** What each of the checkpoint's specs uses: its window, its locale and zone, an action's bound. */
export const USE = {
  viewport: { width: 1280, height: 800 },
  locale: 'en-GB',
  timezoneId: 'UTC',
  actionTimeout: ACTION,
}

/**
 * What a step measured, kept with the test's result and said in its output, where the list
 * reporter shows it, so that a run's figures can be recorded: never asserted on beyond its step.
 */
export function noted(type: string, description: string): void {
  test.info().annotations.push({ type, description })
  console.log(`Checkpoint C, ${type}: ${description}`)
}

// The simulator's truths (P3.08).

/** A 2 × 2 matrix, by rows. */
export type Matrix = readonly [readonly [number, number], readonly [number, number]]
/** A point or a move across the stage, µm, or across the image, pixels. */
export interface Point {
  readonly x: number
  readonly y: number
}
/** A position of the stage, µm. */
export interface Position extends Point {
  readonly z: number
}

/** Each axis's conditions, as the truths give them. */
export interface AxisTruth {
  readonly axis: string
  readonly end: { readonly min: number; readonly max: number } | null
  readonly reversed: boolean
  readonly play_um: number
}

/** What the checkpoint reads of the truths. */
export interface Truths {
  readonly camera: {
    readonly mount_rotation_deg: number
    readonly mount_flipped: boolean
    readonly pixel: number
    readonly optics_dust: readonly { readonly centre: readonly [number, number] }[]
  }
  readonly stage: readonly AxisTruth[]
  readonly target: { readonly kind: string; readonly centre: Point } | null
  readonly image_to_stage: Matrix
}

/** The simulator's truths now. */
export async function truths(service: Service): Promise<Truths> {
  return (await read(service, 'simulation', 'truths')) as Truths
}

/** What a frame of the simulated camera would truly see now, as far as the checkpoint reads it. */
export interface CameraTruth {
  /** Where the carriage truly is: the frame's middle looks at its x and y, µm. */
  readonly stage: Position
  /** The z that puts the slide in focus at the frame's middle, µm. */
  readonly in_focus_z: number
}

export async function cameraTruth(service: Service): Promise<CameraTruth> {
  return (await read(service, 'simulation', 'camera_truth')) as CameraTruth
}

/** One axis's truth, by name. */
export function axisOf(said: Truths, axis: 'x' | 'y' | 'z'): AxisTruth {
  const found = said.stage.find((one) => one.axis.toLowerCase() === axis)
  if (found === undefined) throw new Error(`the truths have no ${axis}: ${JSON.stringify(said)}`)
  return found
}

/** `matrix`'s inverse times `v`. */
export function solve(matrix: Matrix, v: Point): Point {
  const [[a, b], [c, d]] = matrix
  const det = a * d - b * c
  return { x: (d * v.x - b * v.y) / det, y: (a * v.y - c * v.x) / det }
}

/**
 * The depth of field of the simulator's 10× NA 0.28 on its 2.4 µm sites, µm: λn / NA² + ne / (M
 * NA), as P3.03's kit test and P3.10's autofocus test take it.
 */
export const DEPTH_OF_FIELD = 0.55 / (0.28 * 0.28) + 2.4 / (10 * 0.28)

/** Where the service says the stage is, µm. */
export async function position(service: Service): Promise<Position> {
  return (await read(service, 'stage', 'position')) as Position
}

/** The stage still, as the service says, within `bound`. */
export async function still(service: Service, bound = MOVING): Promise<void> {
  await expect.poll(() => read(service, 'stage', 'state'), bound).toBe('idle')
}

/**
 * Where the feature at `at`, pixels from the frame's middle, lies after the carriage moved by
 * `moved`, µm: the image moved by the true matrix's inverse times the carriage's true move, as
 * P3.10's test judges a double-click, with the carriage's truth in place of the stage's count,
 * as the stage has play.
 */
export function landed(at: Point, moved: Point, matrix: Matrix): Point {
  const image = solve(matrix, moved)
  return { x: at.x + image.x, y: at.y + image.y }
}

/**
 * Where the slide's point `on`, µm, lies in the image now, pixels from the frame's middle: a
 * carriage move of `on − carriage` brings it to the middle, the image moving by its true
 * matrix's inverse.
 */
export function inImage(on: Point, carriage: Point, matrix: Matrix): Point {
  const image = solve(matrix, { x: on.x - carriage.x, y: on.y - carriage.y })
  return { x: -image.x, y: -image.y }
}

// The live view, judged.

/** What a preview's frame was judged to be. */
export interface Judged {
  /** Its size, pixels. */
  readonly width: number
  readonly height: number
  /** The mean of its red, green and blue, as its JPEG gives them, 0 to 255. */
  readonly red: number
  readonly green: number
  readonly blue: number
  /**
   * How uneven it is: the worst of its 32-pixel cells' green, linearised from sRGB, against the
   * whole frame's, as a share: 0 for even.
   */
  readonly worst: number
  /** That cell's place, in cells from the top left. */
  readonly at: readonly [number, number]
}

/** How far the frame's colour is from grey: the worst of red's and blue's share off green's. */
export const castOf = (frame: Judged) =>
  Math.max(Math.abs(frame.red / frame.green - 1), Math.abs(frame.blue / frame.green - 1))

/** A frame as a test failing says it. */
export const said = (frame: Judged) =>
  `worst cell ${(frame.worst * 100).toFixed(2)} % off at ${frame.at.join(', ')}; red ${frame.red.toFixed(1)}, green ${frame.green.toFixed(1)}, blue ${frame.blue.toFixed(1)}`

/**
 * The live view's next frame, judged: the preview's next, `grab_jpeg`'s, of a frame exposed
 * after it was asked for, at the camera's size, decoded by the page.
 */
export async function nextFrame(page: Page, service: Service): Promise<Judged> {
  const record = await invoke(service, 'preview', 'grab_jpeg', {})
  const href = (record.output as { href?: string } | null)?.href ?? ''
  const id = href.split('blob/')[1]
  expect(id, `grab_jpeg's blob: ${JSON.stringify(record)}`).toBeDefined()
  const answer = await fetch(`${service.url}${API_PREFIX}/blob/${id}`)
  expect(answer.ok, `the blob: ${answer.status}`).toBe(true)
  const jpeg = Buffer.from(await answer.arrayBuffer()).toString('base64')
  const judged = (await page.evaluate(`(${JUDGE})(${JSON.stringify(jpeg)})`)) as Judged | string
  if (typeof judged === 'string') throw new Error(`the frame couldn't be judged: ${judged}`)
  return judged
}

/** The page's judgement of a JPEG, given as base64: `Judged`, or why not. */
const JUDGE = `async (jpeg) => {
  const bytes = Uint8Array.from(atob(jpeg), (c) => c.charCodeAt(0))
  let bitmap
  try {
    bitmap = await createImageBitmap(new Blob([bytes], { type: 'image/jpeg' }))
  } catch (error) {
    return String(error)
  }
  const { width, height } = bitmap
  const canvas = new OffscreenCanvas(width, height)
  const drawn = canvas.getContext('2d')
  drawn.drawImage(bitmap, 0, 0)
  const { data } = drawn.getImageData(0, 0, width, height)
  const linear = new Float64Array(256).map((_, i) => {
    const c = i / 255
    return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4
  })
  const CELL = 32
  const across = Math.floor(width / CELL)
  const down = Math.floor(height / CELL)
  const cells = []
  for (let cy = 0; cy < down; cy += 1) {
    for (let cx = 0; cx < across; cx += 1) {
      let sum = 0
      for (let y = cy * CELL; y < (cy + 1) * CELL; y += 1) {
        for (let x = cx * CELL; x < (cx + 1) * CELL; x += 1) sum += linear[data[(y * width + x) * 4 + 1]]
      }
      cells.push({ cx, cy, green: sum / (CELL * CELL) })
    }
  }
  const whole = cells.reduce((sum, cell) => sum + cell.green, 0) / cells.length
  let worst = { cx: 0, cy: 0, off: 0 }
  for (const cell of cells) {
    const off = Math.abs(cell.green / whole - 1)
    if (off > worst.off) worst = { cx: cell.cx, cy: cell.cy, off }
  }
  const means = [0, 0, 0]
  for (let i = 0; i < data.length; i += 4) {
    means[0] += data[i]
    means[1] += data[i + 1]
    means[2] += data[i + 2]
  }
  const n = width * height
  return {
    width,
    height,
    red: means[0] / n,
    green: means[1] / n,
    blue: means[2] / n,
    worst: worst.off,
    at: [worst.cx, worst.cy],
  }
}`

/**
 * How even and how grey the live view must be on an empty slide, once the camera is calibrated:
 * each 32-pixel cell's green within 2 % of the whole's, as P3.13's and P3.06's tests hold the
 * flat to, and red and blue within 2 % of green, as P3.07's white balance is held to 1 % on
 * glass, with room for the JPEG.
 */
export const EVEN = 0.02
export const GREY = 0.02

/**
 * The live view even and white on the empty slide: its next frames judged until one is, within
 * `bound`, as the corrections reach the frames after the set's version that holds them.
 */
export async function evenAndWhite(page: Page, service: Service, bound = CHANGE): Promise<Judged> {
  let last: Judged | undefined
  await expect
    .poll(async () => {
      last = await nextFrame(page, service)
      return last.worst <= EVEN && castOf(last) <= GREY ? 'even and white' : said(last)
    }, bound)
    .toBe('even and white')
  return last as Judged
}

// Hands: the pointer's, or the keyboard's alone.

/** How a run presses, types and chooses: by pointer, or by keyboard alone. */
export interface Hands {
  readonly by: 'pointer' | 'keyboard'
  /** Presses `target`: a click, or Tab until it has the focus, then Enter. */
  press(page: Page, target: Locator): Promise<void>
  /** Types `text` in `field`, in place of what it holds, then Enter. */
  type(page: Page, field: Locator, text: string): Promise<void>
  /** Chooses `option` in the select `select`. */
  choose(page: Page, select: Locator, option: string): Promise<void>
}

export const POINTER: Hands = {
  by: 'pointer',
  async press(_page, target) {
    await target.click()
  },
  async type(_page, field, text) {
    await field.click()
    await field.fill(text)
    await field.press('Enter')
  },
  async choose(page, select, option) {
    await select.click()
    await page.getByRole('option', { name: option, exact: true }).click()
  },
}

export const KEYBOARD: Hands = {
  by: 'keyboard',
  async press(page, target) {
    await expect(target).toBeEnabled()
    await tabTo(page, target)
    await page.keyboard.press('Enter')
  },
  async type(page, field, text) {
    await tabTo(page, field)
    await page.keyboard.press('ControlOrMeta+A')
    await page.keyboard.type(text)
    await page.keyboard.press('Enter')
  },
  async choose(page, select, option) {
    await tabTo(page, select)
    await chosenByArrows(page, option)
  },
}

/**
 * `option` chosen in the open select's list by the arrows, down or up, as far as it lies from
 * the option the list opens on, then Enter: as Checkpoint B's `choose`, which goes down alone.
 */
async function chosenByArrows(page: Page, option: string): Promise<void> {
  await page.keyboard.press('Enter')
  const list = page.getByRole('listbox')
  await expect(list).toBeVisible()
  const options = list.getByRole('option')
  const names = (await options.allTextContents()).map((text) => text.replace(/\s+/g, ' ').trim())
  const wanted = names.indexOf(option)
  expect(wanted, `${option} in ${names.join(', ')}`).toBeGreaterThanOrEqual(0)
  const highlighted = async () => {
    const all = await options.evaluateAll((each) =>
      each.map((one) => one.getAttribute('data-highlighted') !== null),
    )
    return all.length === names.length && all.filter(Boolean).length === 1
      ? all.indexOf(true)
      : undefined
  }
  await expect.poll(highlighted).toBeDefined()
  for (let moved = 0; moved < names.length; moved += 1) {
    const now = (await highlighted()) ?? wanted
    if (now === wanted) break
    await page.keyboard.press(now < wanted ? 'ArrowDown' : 'ArrowUp')
    await expect.poll(highlighted).not.toBe(now)
  }
  await expect(options.nth(wanted)).toHaveAttribute('data-highlighted')
  await page.keyboard.press('Enter')
  await expect(list).toBeHidden()
}

/** The rail's tabs, in its order (web/src/app/tabs.ts). */
const RAIL = [
  'View',
  'Control',
  'Slide Scan',
  'Sequence',
  'Gallery',
  'Workspace',
  'Settings',
  'Logging',
  'About',
  'Power',
] as const
export type Tab = (typeof RAIL)[number]

/** The rail. */
export const rail = (page: Page) => page.getByRole('navigation', { name: 'Tabs' })

/** The tab whose link the rail marks as the page's. */
async function tabShown(page: Page): Promise<Tab> {
  for (const name of RAIL) {
    const link = rail(page).getByRole('link', { name, exact: true })
    if ((await link.getAttribute('aria-current')) === 'page') return name
  }
  throw new Error('the rail marks no tab as the page’s')
}

/**
 * Whether the focus is where the app's own keys are taken before the shell sees them: a field,
 * typed in, or a control that the arrows work, such as a select, which Shift+↓ opens.
 */
const inField = async (page: Page) =>
  (await page.evaluate(
    `(() => { const at = document.activeElement; if (at === null) return false; return at.isContentEditable || ['INPUT', 'SELECT', 'TEXTAREA'].includes(at.tagName) || ['combobox', 'listbox', 'slider', 'spinbutton', 'radio'].includes(at.getAttribute('role') ?? '') })()`,
  )) === true

/**
 * The focus taken out of the fields by Tab, as a person without a pointer leaves them: the app's
 * own keys, such as `c`, `a` and the shell's, are typed in a field rather than acted on, and a
 * select takes the arrows.
 */
export async function outOfFields(page: Page): Promise<void> {
  for (let tabbed = 0; await inField(page); tabbed += 1) {
    if (tabbed === 10) throw new Error('ten fields in a row hold the focus')
    await page.keyboard.press('Tab')
  }
}

/**
 * The tab `tab` shown: its link clicked, or by the shell's keys, Shift+↓ and Shift+↑, as many as
 * the rail has between them, the focus first taken out of a field.
 */
export async function goTo(page: Page, hands: Hands, tab: Tab): Promise<void> {
  const link = rail(page).getByRole('link', { name: tab, exact: true })
  if (hands.by === 'pointer') {
    await link.click()
  } else {
    await outOfFields(page)
    const from = RAIL.indexOf(await tabShown(page))
    const to = RAIL.indexOf(tab)
    for (let moved = 0; moved < Math.abs(to - from); moved += 1) {
      await page.keyboard.press(to > from ? 'Shift+ArrowDown' : 'Shift+ArrowUp')
    }
  }
  await expect(link).toHaveAttribute('aria-current', 'page', CHANGE)
}

/** A section's link in Settings' pane. */
export const sectionLink = (page: Page, name: string) =>
  page.getByRole('navigation', { name: 'Settings’ sections' }).getByRole('link', {
    name,
    exact: true,
  })

/** The section Settings shows. */
export const section = (page: Page) => page.locator('.settings-tab .section')

/** Settings' section `name` shown, from Settings. */
export async function inSection(page: Page, hands: Hands, name: string): Promise<void> {
  await hands.press(page, sectionLink(page, name))
  await expect(section(page).locator('#settings-section-title')).toHaveText(name, CHANGE)
}

/** A button by its name, exactly. */
export const button = (within: Page | Locator, name: string) =>
  within.getByRole('button', { name, exact: true })

/**
 * A run of `within`'s button `label` ended well, its part's notice saying `done`. It fails as soon
 * as the notice says otherwise, "Couldn't …" and why, rather than waiting out the run's bound for
 * `done`: the notice is the run's own, which it takes away as it starts.
 */
export async function ranWell(within: Locator, label: string, done: string): Promise<void> {
  const run = within
    .locator('.workflow-run')
    .filter({ has: within.page().getByRole('button', { name: label, exact: true }) })
  const notice = run.locator('.notice')
  await expect(notice).toBeVisible(A_RUN)
  await expect(notice).toContainText(done)
}

/** A region by its name, as each part of a pane is. */
export const region = (within: Page | Locator, name: string) =>
  within.getByRole('region', { name, exact: true })

/** A part of Settings by its heading's id, as P3.12's parts are labelled. */
export const labelled = (page: Page, id: string) => page.locator(`[aria-labelledby="${id}"]`)

/** The wizard's dialog, at the step titled `title`. */
export const wizard = (page: Page, title: string) =>
  page.getByRole('dialog', { name: title, exact: true })

/** The calibrations, in the order the wizard and Settings › Calibration list them. */
export const TASKS = [
  'The stage’s z direction',
  'The stage’s range',
  'The camera',
  'Camera to stage',
]

/** The app opening in `theme`, the wizard let open by itself, from the page's next load on. */
export async function opening(page: Page, theme: Theme = 'light'): Promise<void> {
  await page.addInitScript(
    (look) => {
      localStorage.setItem('tetera.look', look)
      localStorage.setItem('tetera.calibration-wizard', 'on')
    },
    JSON.stringify({ theme, accent: 'magenta' }),
  )
}

/** `owner`'s record as the service keeps it, read through the `settings` Thing's `read`. */
export async function record(
  service: Service,
  owner: string,
): Promise<{ version: number; values: Record<string, unknown> } | null> {
  const done = await invoke(service, 'settings', 'read', { owner })
  return done.output as { version: number; values: Record<string, unknown> } | null
}

/** The stacks' runs, each named, so that its card is found in the Gallery. */
export const STACKS = {
  z_stack: { settings: { name: 'Checkpoint C z-stack' } },
  smart_stack: { settings: { name: 'Checkpoint C smart stack' } },
} as const

/** Swagger UI's address for `workflow`'s run, from /docs. */
export const runDocs = (workflow: string) =>
  `/docs#/default/start_action_api_v1_${workflow}_run_post`
