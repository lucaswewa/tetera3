// What the calibration wizard's end-to-end tests (P3.09) keep in a test's data root before its
// server starts, after the Gallery's seeds (../gallery/seed.ts): the simulated stage's settings,
// and calibrations' records as a server wrote them. The test kit's `tetera-testkit-seed` keeps
// each in the data root's settings store, in place of what was. A store's folder is opened by
// one store at a time, so the test's service is stopped while the bin runs, then started again
// on the same data root. And what the server keeps, read back through its `settings` Thing.
import { execFile } from 'node:child_process'
import { existsSync } from 'node:fs'
import { readFile, writeFile } from 'node:fs/promises'
import { join, resolve } from 'node:path'
import { promisify } from 'node:util'
import { API_PREFIX, type Service } from '../../api/service.js'

/** The seeding bin: TETERA_SEED, or the one the workspace's build makes. */
const SEED =
  process.env.TETERA_SEED ??
  join(
    process.env.CARGO_TARGET_DIR ?? resolve(import.meta.dirname, '..', '..', '..', '..', 'target'),
    'debug',
    process.platform === 'win32' ? 'tetera-testkit-seed.exe' : 'tetera-testkit-seed',
  )

/** An owner's settings: the version they are in, and their values. */
export interface Kept {
  readonly owner: string
  readonly version: number
  readonly values: Readonly<Record<string, unknown>>
}

/**
 * The simulated stage's settings in every test: an end of travel 600 µm either side of the
 * middle in x, and 500 µm in y, where the range is found by the image, and z reversed, so that a
 * move up goes down until the wizard turns it. The records in `records/` were made on it.
 */
export const SIMULATED_STAGE: Kept = {
  owner: 'device.sim-stage',
  version: 1,
  values: {
    x_end: true,
    x_end_min_um: -600,
    x_end_max_um: 600,
    y_end: true,
    y_end_min_um: -500,
    y_end_max_um: 500,
    z_reversed: true,
  },
}

/**
 * The settings `owner` had once every calibration was made on the simulated instrument, as its
 * server wrote them, from `records/` (P3.09's notes): a calibration's record, or the stage's
 * own settings, its `axis_inverted` turned by the wizard.
 */
export async function written(owner: string): Promise<Kept> {
  const text = await readFile(join(import.meta.dirname, 'records', `${owner}.json`), 'utf8')
  const { version, values } = JSON.parse(text) as Omit<Kept, 'owner'>
  return { owner, version, values }
}

/** `settings` kept in `service`'s data root, each in place of what was, the service started again. */
export async function keep(service: Service, settings: readonly Kept[]): Promise<void> {
  if (!existsSync(SEED)) {
    throw new Error(
      `there is no ${SEED}: build it with \`cargo build -p tetera-testkit --bin tetera-testkit-seed\` (\`cargo test --workspace\` does), or name another in TETERA_SEED`,
    )
  }
  const file = join(service.folder, 'seed.json')
  await writeFile(file, JSON.stringify({ settings }))
  await service.stop()
  // A seed it can't keep fails the test, with the bin's own words.
  await promisify(execFile)(SEED, [service.folder, file], { windowsHide: true })
  await service.restart()
}

/** An invocation's record, as the service serves it. */
interface Invoked {
  readonly id: string
  readonly status: string
  readonly output?: unknown
  readonly error?: unknown
}

/** What `service` answers at `path`, asked straight, not through the dev server. */
async function ask(service: Service, path: string, init?: RequestInit): Promise<unknown> {
  const response = await fetch(`${service.url}${API_PREFIX}/${path}`, init)
  if (!response.ok) throw new Error(`${path}: ${response.status} ${await response.text()}`)
  return response.status === 204 ? null : ((await response.json()) as unknown)
}

/** Property `name` of `thing`, as `service` reads it. */
export function property(service: Service, thing: string, name: string): Promise<unknown> {
  return ask(service, `${thing}/${name}`)
}

/** Writes `value` to property `name` of `thing`, as another client of `service` would. */
export async function write(
  service: Service,
  thing: string,
  name: string,
  value: unknown,
): Promise<void> {
  const response = await fetch(`${service.url}${API_PREFIX}/${thing}/${name}`, {
    method: 'PUT',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(value),
  })
  if (!response.ok) throw new Error(`${thing}/${name}: ${response.status} ${await response.text()}`)
}

/**
 * `owner`'s settings as `service` keeps them, read through its `settings` Thing's `read`, as the
 * app reads a calibration's record: `{version, values}`, or null where it keeps none.
 */
export async function read(
  service: Service,
  owner: string,
): Promise<{ version: number; values: Record<string, unknown> } | null> {
  let invoked = (await ask(service, 'settings/read', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ owner }),
  })) as Invoked
  // A read answers in the time of a poll or two: the bound is the test's.
  while (!['completed', 'error', 'cancelled'].includes(invoked.status)) {
    await new Promise((done) => setTimeout(done, 50))
    invoked = (await ask(service, `action_invocations/${invoked.id}`)) as Invoked
  }
  if (invoked.status !== 'completed') {
    throw new Error(`reading ${owner}: ${invoked.status}: ${JSON.stringify(invoked.error)}`)
  }
  return invoked.output as { version: number; values: Record<string, unknown> } | null
}

/** Invokes `thing`'s `action` on `service`, as a person at another client would, to its end. */
export async function invoke(
  service: Service,
  thing: string,
  action: string,
  input: unknown = null,
): Promise<void> {
  let invoked = (await ask(service, `${thing}/${action}`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(input),
  })) as Invoked
  while (!['completed', 'error', 'cancelled'].includes(invoked.status)) {
    await new Promise((done) => setTimeout(done, 50))
    invoked = (await ask(service, `action_invocations/${invoked.id}`)) as Invoked
  }
  if (invoked.status !== 'completed') {
    throw new Error(`${thing}/${action}: ${invoked.status}: ${JSON.stringify(invoked.error)}`)
  }
}
