// Checkpoint A's harness (P1.30): the server on the simulated stage and camera, with the sample
// extensions, as e2e/api/service.ts starts it, logging at Info so that Logging has what was done;
// and what the checkpoint's runs share, by pointer and by keyboard, to find what each step shows.
// Each wait is for what the page shows, or for what the service says, never for a time.
import { access, readFile, writeFile } from 'node:fs/promises'
import { join, resolve } from 'node:path'
import type { Locator, Page } from '@playwright/test'
import { API_PREFIX, expect, type Service } from '../api/service.js'

export { API_PREFIX, expect, test, type Service } from '../api/service.js'

/** The simulated instrument's devices, as `configs/simulated.toml` names them. */
export const SIMULATED = { stage: 'sim-stage', camera: 'sim-camera' } as const

/**
 * The first wait after the page opens: the dev server may be transforming the app's modules for
 * the first time, and the service starting its devices, so it is never the tightest.
 */
export const FIRST_LOAD = { timeout: 30_000 }

/** How long a change of the service's may take to reach the page: a bound, never a wait. */
export const CHANGE = { timeout: 20_000 }

/** How long a workflow's job may take to end on the simulator: a bound, never a wait. */
export const JOB = { timeout: 60_000 }

/**
 * The service logging at Info, to its ring and its file, as `configs/simulated.toml` has it:
 * started again so, before the page opens. P1.10's service logs at Warning.
 */
export async function logAtInfo(service: Service): Promise<void> {
  await service.stop()
  const config = join(service.folder, 'tetera.toml')
  const text = await readFile(config, 'utf8')
  const changed = text
    .replace('filter = "warn"', 'filter = "info"')
    .replace('file = false', 'file = true')
  expect(changed, 'the service’s configuration, as P1.10 writes it').not.toBe(text)
  await writeFile(config, changed)
  await service.restart()
}

/**
 * The app as `npm run build` builds it, which the server serves as `configs/simulated.toml`
 * has it.
 */
export const BUILT_APP = resolve(import.meta.dirname, '..', '..', 'dist')

/**
 * The service serving the built app itself, at its own port, as the checkpoint's script runs it:
 * started again so. The page then opens at `service.url`, with nothing between it and the
 * service. P1.10's service serves none, and the dev server's proxy stands between them.
 */
export async function servingTheApp(service: Service): Promise<void> {
  await access(join(BUILT_APP, 'index.html')).catch(() => {
    throw new Error(`there is no app in ${BUILT_APP}: build it with \`npm run build\` in web/`)
  })
  await service.stop()
  const config = join(service.folder, 'tetera.toml')
  const text = await readFile(config, 'utf8')
  const changed = text.replace(
    `root = '${join(service.folder, 'no-app')}'`,
    `root = '${BUILT_APP}'`,
  )
  expect(changed, 'the service’s configuration, as P1.10 writes it').not.toBe(text)
  await writeFile(config, changed)
  await service.restart()
}

/** What the service says of `property` of `thing`, asked straight. */
export async function read(service: Service, thing: string, property: string): Promise<unknown> {
  const answer = await fetch(`${service.url}${API_PREFIX}/${thing}/${property}`)
  expect(answer.ok, `${thing}/${property}`).toBe(true)
  return answer.json()
}

/** Writes `value` to `property` of `thing`, straight, as a script would. */
export async function write(service: Service, thing: string, property: string, value: unknown) {
  const answer = await fetch(`${service.url}${API_PREFIX}/${thing}/${property}`, {
    method: 'PUT',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify(value),
  })
  expect(answer.ok, `${thing}/${property}: ${await answer.clone().text()}`).toBe(true)
}

/** An invocation's record, as far as the checkpoint reads it. */
export interface Invocation {
  id: string
  status: string
  output?: unknown
  error?: unknown
}

/**
 * Invokes `action` of `thing` with `input`, straight, as a script would, and waits until it has
 * ended: its record, completed.
 */
export async function invoke(
  service: Service,
  thing: string,
  action: string,
  input: unknown = null,
): Promise<Invocation> {
  const started = await fetch(`${service.url}${API_PREFIX}/${thing}/${action}`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify(input),
  })
  expect(started.status, `${thing}/${action}: ${await started.clone().text()}`).toBe(201)
  return ended(service, (await started.json()) as Invocation)
}

/** `record`, once its invocation has ended: completed, or its failure said. */
export async function ended(service: Service, record: Invocation): Promise<Invocation> {
  let now = record
  await expect
    .poll(async () => {
      if (now.status === 'pending' || now.status === 'running') {
        const answer = await fetch(`${service.url}${API_PREFIX}/action_invocations/${now.id}`)
        now = (await answer.json()) as Invocation
      }
      return now.status === 'completed' ? now.status : `${now.status}: ${JSON.stringify(now)}`
    }, JOB)
    .toBe('completed')
  return now
}

/** The status the service gives, as far as the checkpoint reads it. */
export interface StatusSaid {
  level: string
  devices: { role: string; level: string; reasons: string[] }[]
}

/** What the service itself says of the instrument. */
export async function statusOf(service: Service): Promise<StatusSaid> {
  const answer = await fetch(`${service.url}${API_PREFIX}/status/status`)
  expect(answer.ok).toBe(true)
  return (await answer.json()) as StatusSaid
}

// What the shell shows.

/** The rail, and a tab's link in it. */
export const rail = (page: Page) => page.getByRole('navigation', { name: 'Tabs' })
export const tabLink = (page: Page, label: string) =>
  rail(page).getByRole('link', { name: label, exact: true })

/** The tab `label` shown: chosen in the rail, and its view on the page. */
export async function shown(page: Page, label: string, within = {}) {
  await expect(tabLink(page, label)).toHaveAttribute('aria-current', 'page', within)
  await expect(page.getByRole('main', { name: label })).toBeVisible(within)
}

/** The status indicator at the rail's foot, and its level, as `data-level` has it. */
export const indicator = (page: Page) => page.locator('[data-place="status"] button.indicator')

/** A button by its name, exactly. */
export const button = (within: Page | Locator, name: string) =>
  within.getByRole('button', { name, exact: true })

/** A region by its name, exactly, as each tab's parts are. */
export const part = (within: Page | Locator, name: string) =>
  within.getByRole('region', { name, exact: true })

// The live image.

/** The live image in the tab shown, the View tab's or a small one: its box, and its canvas. */
export const liveImage = (page: Page) => page.locator('main .live-image').first()
export const canvas = (page: Page) => liveImage(page).locator('canvas')

/** The frames the live image has drawn, as its canvas counts them. */
export async function framesDrawn(page: Page): Promise<number> {
  return Number((await canvas(page).getAttribute('data-frames')) ?? '0')
}

/** The live image live: its frames coming, more than `beyond` drawn. */
export async function live(page: Page, beyond = 0, within = CHANGE) {
  await expect(liveImage(page)).toHaveAttribute('data-status', 'live', within)
  const from = (await framesDrawn(page)) + beyond
  await expect.poll(() => framesDrawn(page), within).toBeGreaterThan(from)
}

/** Blocks across and down that a signature averages over. */
const BLOCKS = [8, 6] as const

/**
 * What the live image shows, coarsely: the mean brightness of each of its 8 × 6 blocks, 0 to 255.
 * A frame's noise averages away in a block, so two frames of the same field are close, and a field
 * moved or another specimen is far.
 */
export async function signature(page: Page): Promise<number[]> {
  const [across, down] = BLOCKS
  const means = await page.evaluate(`(() => {
    const canvas = document.querySelector('main .live-image canvas')
    if (canvas === null || canvas.width === 0 || canvas.height === 0) return null
    const { data, width, height } = canvas.getContext('2d').getImageData(0, 0, canvas.width, canvas.height)
    const sums = new Array(${across * down}).fill(0)
    const counts = new Array(${across * down}).fill(0)
    for (let y = 0; y < height; y += 2) {
      const row = Math.min(${down - 1}, Math.floor((y * ${down}) / height))
      for (let x = 0; x < width; x += 2) {
        const i = (y * width + x) * 4
        const block = row * ${across} + Math.min(${across - 1}, Math.floor((x * ${across}) / width))
        sums[block] += (data[i] + data[i + 1] + data[i + 2]) / 3
        counts[block] += 1
      }
    }
    return sums.map((sum, block) => sum / counts[block])
  })()`)
  if (!Array.isArray(means)) throw new Error('the live image has drawn nothing yet')
  return means as number[]
}

/** The live image's mean colour: its red, green and blue, each 0 to 255. */
export async function colourOf(page: Page): Promise<{ red: number; green: number; blue: number }> {
  const mean = await page.evaluate(`(() => {
    const canvas = document.querySelector('main .live-image canvas')
    if (canvas === null || canvas.width === 0 || canvas.height === 0) return null
    const { data } = canvas.getContext('2d').getImageData(0, 0, canvas.width, canvas.height)
    const sums = [0, 0, 0]
    let count = 0
    for (let i = 0; i < data.length; i += 16) {
      sums[0] += data[i]
      sums[1] += data[i + 1]
      sums[2] += data[i + 2]
      count += 1
    }
    return sums.map((sum) => sum / count)
  })()`)
  if (!Array.isArray(mean)) throw new Error('the live image has drawn nothing yet')
  const [red = 0, green = 0, blue = 0] = mean as number[]
  return { red, green, blue }
}

/** How far apart two signatures are: the mean of their blocks' differences, 0 to 255. */
export function apart(one: readonly number[], other: readonly number[]): number {
  const sum = one.reduce((total, value, block) => total + Math.abs(value - (other[block] ?? 0)), 0)
  return sum / one.length
}

/**
 * The live image showing something other than `before`: the signature of a frame drawn after the
 * call, further from `before` than `noise` five times over and than 1, for a field moved or
 * another specimen. `noise` is how far two frames of the same field are apart.
 */
export async function changedFrom(page: Page, before: readonly number[], noise: number) {
  const bound = Math.max(1, 5 * noise)
  await expect.poll(async () => apart(await signature(page), before), CHANGE).toBeGreaterThan(bound)
}

/** How far two frames of the same field are apart, from two signatures a few frames apart. */
export async function noiseOf(page: Page): Promise<{ signature: number[]; noise: number }> {
  const first = await signature(page)
  await live(page, 3)
  const second = await signature(page)
  return { signature: second, noise: apart(first, second) }
}

// The Control tab.

type Axis = 'x' | 'y' | 'z'
const AXES = ['x', 'y', 'z'] as const

/** Where the Control tab's line says the stage is along `name`. */
export const axis = (page: Page, name: Axis) => page.locator(`.where [data-axis="${name}"]`)

/** Where the line says the stage is along `name`, µm. */
async function shownAt(page: Page, name: Axis): Promise<number> {
  const text = (await axis(page, name).textContent()) ?? ''
  return Number(text.replace(name, '').replace('\u2212', '-').trim())
}

/** `um` as the line shows it: to a tenth, and never −0.0. */
const tenths = (um: number) => um.toFixed(1).replace(/^-(0\.0)$/, '$1')

/**
 * Where the service says the stage is, to tenths of a µm, as the Gallery writes a place:
 * `(x, y, z)`.
 */
export async function stageAt(service: Service): Promise<string> {
  const at = (await read(service, 'stage', 'position')) as Record<Axis, number>
  return `(${AXES.map((name) => tenths(at[name])).join(', ')})`
}

/** The stage still, and the Control tab's line showing where the service says it is. */
export async function stopped(page: Page, service: Service) {
  await expect(part(page, 'Stage').locator('.doing')).toHaveText('', CHANGE)
  await expect
    .poll(async () => {
      const at = (await read(service, 'stage', 'position')) as Record<Axis, number>
      const said = AXES.map((name) => tenths(at[name])).join(' ')
      const shown = (await Promise.all(AXES.map((name) => shownAt(page, name)))).map(tenths)
      return shown.join(' ') === said ? 'where it is' : `${shown.join(' ')}, not ${said}`
    }, CHANGE)
    .toBe('where it is')
}

/** The Control tab, once it shows where the stage is: at the origin, as it starts. */
export async function atOrigin(page: Page, within = CHANGE) {
  await expect(axis(page, 'x')).toHaveText('x 0.0', within)
  await expect(axis(page, 'y')).toHaveText('y 0.0')
  await expect(axis(page, 'z')).toHaveText('z 0.0')
}

// The Gallery.

/** A dataset's card, by its name. */
export const card = (page: Page, name: string | RegExp) =>
  page.getByRole('list', { name: 'Datasets' }).getByRole('article', { name, exact: true })

/** `picture`, an image, loaded, `width` pixels across. */
export async function loaded(picture: Locator, width?: number) {
  await expect(picture).toBeVisible()
  const across = () =>
    picture.evaluate(
      (i) => (i as unknown as { complete: boolean; naturalWidth: number }).naturalWidth,
    )
  if (width === undefined) await expect.poll(across, CHANGE).toBeGreaterThan(0)
  else await expect.poll(across, CHANGE).toBe(width)
}

/** What the viewer's canvas holds, for raw frames drawn in the page: its size, and if blank. */
export function painted(page: Page) {
  return page.evaluate(`(() => {
    const canvas = document.querySelector('.viewer canvas')
    if (canvas === null || canvas.width === 0) return null
    const { data } = canvas.getContext('2d').getImageData(0, 0, canvas.width, canvas.height)
    let [low, high] = [255, 0]
    for (let i = 0; i < data.length; i += 4) [low, high] = [Math.min(low, data[i]), Math.max(high, data[i])]
    return { width: canvas.width, height: canvas.height, blank: low === high }
  })()`)
}

// The keyboard alone.

/** Whether `target` has the focus. */
async function focused(target: Locator): Promise<boolean> {
  if ((await target.count()) === 0) return false
  return target.evaluate(
    (element) =>
      element ===
      (element as unknown as { ownerDocument: { activeElement: unknown } }).ownerDocument
        .activeElement,
  )
}

/** What has the focus, as a test failing says it. */
async function focusSaid(page: Page): Promise<string> {
  return page.evaluate(`(() => {
    const element = document.activeElement
    if (element === null) return 'nothing'
    const name = element.getAttribute('aria-label') ?? element.textContent ?? ''
    return element.tagName.toLowerCase() + ' "' + name.trim().slice(0, 40) + '"'
  })()`)
}

/**
 * Presses Tab, or Shift+Tab going `back`, until `target` has the focus: as someone would who has
 * only the keyboard. Fails, saying what had the focus last, if `target` isn't reached within
 * `limit` presses.
 */
export async function tabTo(page: Page, target: Locator, { back = false, limit = 120 } = {}) {
  for (let presses = 0; presses <= limit; presses += 1) {
    if (await focused(target)) return
    await page.keyboard.press(back ? 'Shift+Tab' : 'Tab')
  }
  throw new Error(
    `${limit} presses of ${back ? 'Shift+Tab' : 'Tab'} didn’t reach ${target}: the focus is on ${await focusSaid(page)}`,
  )
}
