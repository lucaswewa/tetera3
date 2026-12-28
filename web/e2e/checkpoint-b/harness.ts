// Checkpoint B's harness (P2.19): what its runs share, by pointer and by keyboard, beside
// Checkpoint A's (P1.30), whose helpers it takes as they are. Each step starts the server as
// e2e/api/service.ts does, with the devices the step's configuration in configs/ names, read from
// its `[devices]` table, as the drivers' own server tests read them (P2.04, P2.05). A device's own
// settings are the settings store's, as a person writes them in Settings or the script writes
// them before the first start: so a step's service starts without the device, and is started
// again with it once its settings are written, and the device is never opened with settings
// that could name another, such as a real camera beside a simulated one. Each wait is for what
// the page shows, or for what the service says, never for a time.
import { readFileSync } from 'node:fs'
import { mkdir, readFile, writeFile } from 'node:fs/promises'
import { join, resolve } from 'node:path'
import AxeBuilder from '@axe-core/playwright'
import type { Locator, Page } from '@playwright/test'
import {
  API_PREFIX,
  CHANGE,
  expect,
  liveImage,
  type Invocation,
  type Service,
} from '../checkpoint-a/checkpoint.js'

export {
  API_PREFIX,
  CHANGE,
  FIRST_LOAD,
  JOB,
  apart,
  button,
  canvas,
  changedFrom,
  colourOf,
  ended,
  expect,
  framesDrawn,
  indicator,
  invoke,
  live,
  liveImage,
  loaded,
  logAtInfo,
  noiseOf,
  part,
  rail,
  read,
  servingTheApp,
  shown,
  signature,
  statusOf,
  tabLink,
  tabTo,
  test,
  write,
  type Invocation,
  type Service,
} from '../checkpoint-a/checkpoint.js'
export {
  RUN,
  USE,
  capturedName,
  downloaded,
  field,
  pad,
  section,
  sectionLink,
} from '../checkpoint-a/steps.js'

/** The repository's root. */
export const ROOT = resolve(import.meta.dirname, '..', '..', '..')

/** The configurations the repository ships, which each step names. */
export const CONFIGS = join(ROOT, 'configs')

/** The file `name` that cargo builds in the workspace's target, for `profile`. */
export function inTarget(name: string, profile = 'debug'): string {
  return join(process.env.CARGO_TARGET_DIR ?? join(ROOT, 'target'), profile, name)
}

/** The binary `name`, as `cargo build` makes it in the workspace's target, on this system. */
export function built(name: string, profile = 'debug'): string {
  return inTarget(process.platform === 'win32' ? `${name}.exe` : name, profile)
}

/**
 * The keys and values of the table `table` in the configuration `file` of configs/, as far as
 * the checkpoint reads them: each `key = "text"`, `key = 'text'`, number or boolean on a line of
 * its own, as every file there writes them. A test that reads a key the file doesn't have fails,
 * naming both.
 */
export function tableOf(file: string, table: string): Record<string, string | number | boolean> {
  const text = readFileSync(join(CONFIGS, file), 'utf8')
  const lines = text.split(/\r?\n/)
  const start = lines.findIndex((line) => line.trim() === `[${table}]`)
  if (start < 0) throw new Error(`configs/${file} has no [${table}] table`)
  const values: Record<string, string | number | boolean> = {}
  for (const line of lines.slice(start + 1)) {
    const said = line.replace(/\s+#.*$/, '').trim()
    if (said.startsWith('[')) break
    const pair = /^([A-Za-z0-9_-]+)\s*=\s*(.+)$/.exec(said)
    if (pair === null) continue
    const [, key = '', value = ''] = pair
    values[key] = /^["']/.test(value)
      ? value.slice(1, -1)
      : value === 'true' || value === 'false'
        ? value === 'true'
        : Number(value)
  }
  return values
}

/** The devices the configuration `file` in configs/ names, by role, from its `[devices]`. */
export function devicesOf(file: string): Record<string, string> {
  const named = tableOf(file, 'devices')
  return Object.fromEntries(Object.entries(named).map(([role, kind]) => [role, String(kind)]))
}

/** A device's settings, as the settings store keeps them, under `device.<kind>`. */
export interface DeviceSettings {
  /** The provider's version of them: 1 for every provider of M2's. */
  readonly version?: number
  readonly values: Readonly<Record<string, unknown>>
}

/**
 * `service` started again with `role` filled by a device of `kind`, as the step's configuration
 * names it, and with `settings`, if given, written to its data root's settings store first, as
 * Settings or the script writes them: so the device is made with them, at the start, as a
 * provider takes its settings (ADR-0015). The service was started without that role.
 */
export async function fitted(
  service: Service,
  role: string,
  kind: string,
  settings?: DeviceSettings,
): Promise<void> {
  await service.stop()
  if (settings !== undefined) {
    const folder = join(service.folder, 'settings')
    await mkdir(folder, { recursive: true })
    const kept = { version: settings.version ?? 1, values: settings.values }
    await writeFile(join(folder, `device.${kind}.json`), JSON.stringify(kept))
  }
  const config = join(service.folder, 'tetera.toml')
  const text = await readFile(config, 'utf8')
  expect(text, `the service’s ${role} is filled once, by this`).not.toMatch(
    new RegExp(`^${role} = `, 'm'),
  )
  const changed = text.replace('[devices]\n', `[devices]\n${role} = ${JSON.stringify(kind)}\n`)
  expect(changed, 'the service’s configuration, as P1.10 writes it').not.toBe(text)
  await writeFile(config, changed)
  await service.restart()
}

/**
 * Sets `variables` in this process's environment, which the service's process takes as it
 * starts; the function returned puts back what was there.
 */
export function withEnvironment(variables: Readonly<Record<string, string>>): () => void {
  const before = Object.fromEntries(
    Object.keys(variables).map((name) => [name, process.env[name]] as const),
  )
  Object.assign(process.env, variables)
  return () => {
    for (const [name, value] of Object.entries(before)) {
      if (value === undefined) delete process.env[name]
      else process.env[name] = value
    }
  }
}

/**
 * Invokes `action` of `thing` with `input`, straight, as a script would, and leaves it running:
 * its record, as the service took it. Checkpoint A's `invoke` waits for its end.
 */
export async function begun(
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
  return (await started.json()) as Invocation
}

/** The themes each step's looks are compared in. */
export const THEMES = ['light', 'dark'] as const
export type Theme = (typeof THEMES)[number]

/** The app opening in `theme`, as Settings keeps it, from the page's next load on. */
export async function inTheme(page: Page, theme: Theme): Promise<void> {
  await page.addInitScript(
    (kept) => localStorage.setItem('tetera.look', kept),
    JSON.stringify({ theme, accent: 'magenta' }),
  )
}

/** What axe finds on the page, or only `within`, for what hides the rest, as a dialog does. */
export async function axe(page: Page, within?: string): Promise<void> {
  const builder = new AxeBuilder({ page })
  const results = await (within === undefined ? builder : builder.include(within)).analyze()
  expect(
    results.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target).join(', ')}`),
  ).toEqual([])
}

/** The pointer moved off the page's tools, and their tooltips gone, before a screenshot. */
export async function away(page: Page): Promise<void> {
  await page.mouse.move(640, 799)
  await expect(page.getByRole('tooltip')).toHaveCount(0)
}

/** The view of the tab shown, as a screenshot takes it. */
export const view = (page: Page) => page.locator('main .view')

/** Moves `count` tabs down the rail, or up it, by the shell's keys: Shift+↓ and Shift+↑. */
export async function tabs(page: Page, count: number, up = false): Promise<void> {
  for (let moved = 0; moved < count; moved += 1) {
    await page.keyboard.press(up ? 'Shift+ArrowUp' : 'Shift+ArrowDown')
  }
}

/**
 * Chooses `option` in the select that has the focus: opened by Enter, then the arrows, as
 * Checkpoint A's keyboard run chooses. The list takes the keys once it highlights an option, and
 * it moves its highlight after each key: each is waited for, so no key is lost or runs past.
 */
export async function choose(page: Page, option: string): Promise<void> {
  await page.keyboard.press('Enter')
  const list = page.getByRole('listbox')
  await expect(list).toBeVisible()
  const wanted = list.getByRole('option', { name: option, exact: true })
  const highlighted = async () => {
    const texts = await list.locator('[role="option"][data-highlighted]').allTextContents()
    return texts.length === 1 ? texts[0]?.replace(/\s+/g, ' ').trim() : undefined
  }
  await expect.poll(highlighted).toBeDefined()
  for (let moved = 0; moved < 20; moved += 1) {
    if ((await wanted.getAttribute('data-highlighted')) !== null) break
    const before = await highlighted()
    await page.keyboard.press('ArrowDown')
    await expect
      .poll(async () => {
        const now = await highlighted()
        return now !== undefined && now !== before
      })
      .toBe(true)
  }
  await expect(wanted).toHaveAttribute('data-highlighted')
  await page.keyboard.press('Enter')
  await expect(list).toBeHidden()
}

/** The status's details, as the indicator at the rail's foot opens them. */
export const statusDetails = (page: Page) =>
  page.getByRole('dialog', { name: 'The microscope’s status', exact: true })

/** A device's line in the status's details, by its role. */
export const deviceLine = (details: Locator, role: string) =>
  details.locator(`[data-role="${role}"]`)

// The live image's frames, as the page hears them.

/** A preview frame as it arrived, from its header (web/src/features/live-image/header.ts). */
export interface Arrival {
  /** The camera's sequence number. */
  readonly sequence: number
  /** Its exposure's start and end, ns on the instrument's monotonic clock. */
  readonly exposureStart: number
  readonly exposureEnd: number
  /** Its exposure's end, and when the service sent it, µs since the epoch. */
  readonly exposureEndUtc: number
  readonly sentUtc: number
  /** The preview's size, pixels, and its JPEG's, bytes. */
  readonly width: number
  readonly height: number
  readonly bytes: number
  /** From the last acknowledged frame's exposure's end to its acknowledgement, ms. */
  readonly latency: number | undefined
}

/** `payload` read as a preview frame, if it is one: `TPV1`, then its header. */
export function arrival(payload: Buffer): Arrival | undefined {
  if (payload.length < 72 || payload.toString('latin1', 0, 4) !== 'TPV1') return undefined
  const length = payload.readUInt16LE(4)
  const u64 = (at: number) => Number(payload.readBigUInt64LE(at))
  const latency = payload.readUInt32LE(64)
  return {
    sequence: u64(8),
    exposureStart: u64(16),
    exposureEnd: u64(24),
    exposureEndUtc: u64(32),
    sentUtc: u64(40),
    width: payload.readUInt32LE(48),
    height: payload.readUInt32LE(52),
    bytes: payload.length - length,
    latency: latency === 0xffff_ffff ? undefined : latency / 1000,
  }
}

/** The page's preview frames, as they arrive over its sockets, from now on. */
export function heard(page: Page): Arrival[] {
  const frames: Arrival[] = []
  page.on('websocket', (socket) =>
    socket.on('framereceived', ({ payload }) => {
      const frame = typeof payload === 'string' ? undefined : arrival(payload)
      if (frame !== undefined) frames.push(frame)
    }),
  )
  return frames
}

/** How long a frame was exposed, ms, as its header says. */
export const exposureOf = (frame: Arrival) => (frame.exposureEnd - frame.exposureStart) / 1e6

/**
 * The frames following an exposure of `ms`: the last three heard, each exposed for it, to a
 * microsecond, so that frames exposed before the change, still on their way, have passed.
 */
export async function framesFollow(frames: readonly Arrival[], ms: number): Promise<void> {
  const from = frames.length
  await expect
    .poll(() => {
      const last = frames.slice(Math.max(from, frames.length - 3))
      const said = last.map((frame) => exposureOf(frame).toFixed(3)).join(', ')
      return last.length === 3 && last.every((frame) => Math.abs(exposureOf(frame) - ms) < 0.002)
        ? 'followed'
        : `the last frames exposed for ${said || 'nothing yet'} ms`
    }, CHANGE)
    .toBe('followed')
}

/** The live image's mean brightness, 0 to 255, as its canvas draws it now. */
export async function brightnessOf(page: Page): Promise<number> {
  await expect(liveImage(page)).toHaveAttribute('data-status', 'live')
  const means = await page.evaluate(`(() => {
    const canvas = document.querySelector('main .live-image canvas')
    if (canvas === null || canvas.width === 0 || canvas.height === 0) return null
    const { data } = canvas.getContext('2d').getImageData(0, 0, canvas.width, canvas.height)
    let sum = 0
    let count = 0
    for (let i = 0; i < data.length; i += 16) {
      sum += (data[i] + data[i + 1] + data[i + 2]) / 3
      count += 1
    }
    return sum / count
  })()`)
  if (typeof means !== 'number') throw new Error('the live image has drawn nothing yet')
  return means
}

/** The share of the live image's pixels that are black, or nearly: 0 to 1. */
export async function blackShare(page: Page): Promise<number> {
  const share = await page.evaluate(`(() => {
    const canvas = document.querySelector('main .live-image canvas')
    if (canvas === null || canvas.width === 0 || canvas.height === 0) return null
    const { data } = canvas.getContext('2d').getImageData(0, 0, canvas.width, canvas.height)
    let black = 0
    let count = 0
    for (let i = 0; i < data.length; i += 16) {
      if ((data[i] + data[i + 1] + data[i + 2]) / 3 < 12) black += 1
      count += 1
    }
    return black / count
  })()`)
  if (typeof share !== 'number') throw new Error('the live image has drawn nothing yet')
  return share
}

/** A number as the Gallery's cards write one: to three places, with no zeros trailing. */
export const asCardWrites = (value: number) => String(Number(value.toFixed(3)))
