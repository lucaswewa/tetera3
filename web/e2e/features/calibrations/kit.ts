// What the calibrations' end-to-end tests share (P3.12): the records the server wrote in a run on
// the simulator (records/*.json, ADR-0039), seeded into a test's data root with the test kit's
// `tetera-testkit-seed`, as the Gallery's tests seed datasets (P1.27), the test's service stopped
// while it runs and started again; Settings opened at a section in a theme; the service's
// properties and actions, asked straight, as a test sets up the instrument or reads what a run
// left; and axe.
import AxeBuilder from '@axe-core/playwright'
import type { Locator, Page } from '@playwright/test'
import { execFile } from 'node:child_process'
import { existsSync, readFileSync } from 'node:fs'
import { writeFile } from 'node:fs/promises'
import { join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { promisify } from 'node:util'
import { API_PREFIX, expect, type Service } from '../../api/service.js'

/** The seeding bin: TETERA_SEED, or the one the workspace's build makes. */
const SEED =
  process.env.TETERA_SEED ??
  join(
    process.env.CARGO_TARGET_DIR ?? resolve(import.meta.dirname, '..', '..', '..', '..', 'target'),
    'debug',
    process.platform === 'win32' ? 'tetera-testkit-seed.exe' : 'tetera-testkit-seed',
  )

/** A record as the settings store keeps it. */
export interface KeptRecord {
  readonly version: number
  readonly values: Record<string, unknown>
}

/** Each record's owner, by its file's name. */
export const OWNERS = {
  camera: 'calibration.camera',
  background: 'calibration.background',
  sets: 'calibration.sets',
  stage: 'calibration.stage',
  mapping: 'calibration.camera_stage_mapping',
} as const

/** A record's file. */
export type RecordName = keyof typeof OWNERS

/** The record the server wrote, as kept in `records/<name>.json`. */
export function written(name: RecordName): KeptRecord {
  const file = fileURLToPath(new URL(`records/${name}.json`, import.meta.url))
  return JSON.parse(readFileSync(file, 'utf8')) as KeptRecord
}

/** A setting kept, as the settings store keeps it, with its owner. */
export interface SeededSetting extends KeptRecord {
  readonly owner: string
}

/** `settings` kept in `service`'s data root, the service stopped meanwhile and started again. */
export async function seedSettings(
  service: Service,
  settings: readonly SeededSetting[],
): Promise<void> {
  if (!existsSync(SEED)) {
    throw new Error(
      `there is no ${SEED}: build it with \`cargo build -p tetera-testkit --bin tetera-testkit-seed\` (\`cargo test --workspace\` does), or name another in TETERA_SEED`,
    )
  }
  const file = join(service.folder, 'calibrations-seed.json')
  await writeFile(file, JSON.stringify({ settings }))
  await service.stop()
  // A seed it can't write fails the test, with the bin's own words.
  await promisify(execFile)(SEED, [service.folder, file], { windowsHide: true })
  await service.restart()
}

/** The records named, as the server wrote them, kept in `service`'s data root. */
export async function seedRecords(
  service: Service,
  names: readonly RecordName[] = ['camera', 'background', 'sets', 'stage', 'mapping'],
): Promise<void> {
  await seedSettings(
    service,
    names.map((name) => ({ owner: OWNERS[name], ...written(name) })),
  )
}

/**
 * The first wait after the page opens: the dev server may be transforming the tab's modules for
 * the first time, and the service starting its devices, so it is never the tightest.
 */
export const FIRST_LOAD = { timeout: 30_000 }

/** Settings at `section`, in `theme`, kept before the page loads, once the Things are described. */
export async function open(
  page: Page,
  service: Service,
  section: string,
  theme: 'light' | 'dark' = 'light',
): Promise<void> {
  expect(service.running).toBe(true)
  await page.addInitScript(
    (kept) => localStorage.setItem('tetera.look', kept),
    JSON.stringify({ theme, accent: 'magenta' }),
  )
  await page.goto(`/#/settings/${section}`)
  const pane = page.getByRole('navigation', { name: 'Settings’ sections' })
  await expect(pane.getByRole('link', { name: 'Simulation', exact: true })).toBeVisible(FIRST_LOAD)
}

/** What axe finds on the page, or only in `within`, for what hides the rest, as a dialog does. */
export async function axe(page: Page, within?: string): Promise<void> {
  const builder = new AxeBuilder({ page })
  const results = await (within === undefined ? builder : builder.include(within)).analyze()
  expect(
    results.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target).join(', ')}`),
  ).toEqual([])
}

/** What the service says of `property` of `thing`, asked straight. */
export async function read(service: Service, thing: string, property: string): Promise<unknown> {
  const answer = await fetch(`${service.url}${API_PREFIX}/${thing}/${property}`)
  expect(answer.ok, `${thing}.${property}: ${answer.status}`).toBe(true)
  return answer.json()
}

/** Writes `value` to `property` of `thing`, asked straight, as a test sets up the instrument. */
export async function write(
  service: Service,
  thing: string,
  property: string,
  value: unknown,
): Promise<void> {
  const answer = await fetch(`${service.url}${API_PREFIX}/${thing}/${property}`, {
    method: 'PUT',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(value),
  })
  expect(answer.ok, `${thing}.${property}: ${answer.status} ${await answer.text()}`).toBe(true)
}

/** Runs `action` of `thing` with `input` to its end, asked straight: its output. */
export async function act(
  service: Service,
  thing: string,
  action: string,
  input: unknown,
): Promise<unknown> {
  const started = await fetch(`${service.url}${API_PREFIX}/${thing}/${action}`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(input),
  })
  expect(started.status, `${thing}.${action}`).toBe(201)
  let record = (await started.json()) as { status: string; href: string; output: unknown }
  const ends = ['completed', 'error', 'cancelled']
  await expect
    .poll(async () => {
      if (!ends.includes(record.status)) {
        record = (await (await fetch(record.href)).json()) as typeof record
      }
      return record.status
    })
    .toBe('completed')
  return record.output
}

/** The record of `owner` the server keeps now, read through `settings`' `read`. */
export async function kept(service: Service, owner: string): Promise<KeptRecord | null> {
  return (await act(service, 'settings', 'read', { owner })) as KeptRecord | null
}

/**
 * Each key of `value`, nested, with the type of what it holds: two records of one shape give
 * the same keys, whatever they measured. A list gives its first item's.
 */
export function shape(value: unknown, path = ''): string[] {
  if (Array.isArray(value)) {
    return [`${path}: list`, ...(value.length > 0 ? shape(value[0], `${path}[]`) : [])]
  }
  if (value !== null && typeof value === 'object') {
    return Object.entries(value)
      .sort(([a], [b]) => a.localeCompare(b))
      .flatMap(([key, held]) => shape(held, path === '' ? key : `${path}.${key}`))
  }
  return [`${path}: ${value === null ? 'null' : typeof value}`]
}

/** The stylesheet that hides the live image while a look is taken: its frames change. */
export const NO_LIVE_IMAGE = fileURLToPath(new URL('no-live-image.css', import.meta.url))

/** The button named `name` in `within`. */
export const button = (within: Page | Locator, name: string) =>
  within.getByRole('button', { name, exact: true })

/** The part titled by the heading `id`. */
export const part = (page: Page, id: string) => page.locator(`[aria-labelledby="${id}"]`)

/**
 * How long a calibration may run on the simulator before a test fails: the bound of a failure,
 * never what a test waits. Each ran in under a minute and a half on the simulator, two tests at
 * once (the notes), so a loaded machine has room.
 */
export const RUN_LIMIT = { timeout: 300_000 }

/** A test's own bound, with a calibration's run in it: the run's, and a start and a page's load. */
export const WITH_A_RUN = RUN_LIMIT.timeout + 90_000
