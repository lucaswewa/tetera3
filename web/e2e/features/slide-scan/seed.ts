// The calibrations a scan needs, kept in a test's data root for the Slide Scan tab's end-to-end
// tests (P4.07): the camera–stage mapping, to find each field, and the background, to tell glass
// from sample, as runs of the server's own workflows on the simulator wrote them
// (e2e/features/calibrations/records, ADR-0039). The test kit's `tetera-testkit-seed` keeps them
// in the server's own settings store, as they are given (P3.00); a data root is opened by one
// server at a time, so the test's service is stopped while it runs, then started again. And a
// record read back as the server keeps it, through the `settings` Thing, so that a change of its
// shape shows (ADR-0039, 8).
import { execFile } from 'node:child_process'
import { existsSync } from 'node:fs'
import { readFile, writeFile } from 'node:fs/promises'
import { join, resolve } from 'node:path'
import { promisify } from 'node:util'
import { API_PREFIX, expect, type Service } from '../../api/service.js'
import { reread, type Invocation } from './tab.js'

/** The seeding bin: TETERA_SEED, or the one the workspace's build makes. */
const SEED =
  process.env.TETERA_SEED ??
  join(
    process.env.CARGO_TARGET_DIR ?? resolve(import.meta.dirname, '..', '..', '..', '..', 'target'),
    'debug',
    process.platform === 'win32' ? 'tetera-testkit-seed.exe' : 'tetera-testkit-seed',
  )

/** Each record a scan reads, by its owner, as ADR-0039 names them. */
export const OWNERS = {
  mapping: 'calibration.camera_stage_mapping',
  background: 'calibration.background',
} as const

/** A record a scan reads. */
export type Calibration = keyof typeof OWNERS

/** A record as the settings store keeps it. */
export interface Kept {
  readonly version: number
  readonly values: Record<string, unknown>
}

/** The record the server wrote in a run on the simulator, as its file keeps it. */
export async function written(name: Calibration): Promise<Kept> {
  const file = new URL(`../calibrations/records/${name}.json`, import.meta.url)
  return JSON.parse(await readFile(file, 'utf8')) as Kept
}

/** The records `names`, as the server wrote them, kept in `service`'s data root. */
export async function calibrate(service: Service, names: readonly Calibration[]): Promise<void> {
  if (!existsSync(SEED)) {
    throw new Error(
      `there is no ${SEED}: build it with \`cargo build -p tetera-testkit --bin tetera-testkit-seed\` (\`cargo test --workspace\` does), or name another in TETERA_SEED`,
    )
  }
  const settings = await Promise.all(
    names.map(async (name) => ({ owner: OWNERS[name], ...(await written(name)) })),
  )
  const file = join(service.folder, 'slide-scan-seed.json')
  await writeFile(file, JSON.stringify({ settings }))
  await service.stop()
  // A seed it can't keep fails the test, with the bin's own words.
  await promisify(execFile)(SEED, [service.folder, file], { windowsHide: true })
  await service.restart()
}

/** The record of `owner` the service keeps now, read through `settings`' `read`. */
export async function kept(service: Service, owner: string): Promise<Kept | null> {
  const started = await fetch(`${service.url}${API_PREFIX}/settings/read`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ owner }),
  })
  expect(started.status, await started.clone().text()).toBe(201)
  let record = (await started.json()) as Invocation
  // A read of the store answers at once: a few polls at most.
  await expect
    .poll(async () => (record = await reread(service, record)).status, { timeout: 10_000 })
    .toBe('completed')
  return record.output as Kept | null
}

/**
 * The simulated slide made tissue, as the plan's calibrated server has it (m4.md, "The servers
 * the tests start"): from the camera's next frame. The simulation keeps nothing, so it is set
 * again after each start of the service.
 */
export async function tissue(service: Service): Promise<void> {
  const property = `${service.url}${API_PREFIX}/simulation/sample_type`
  const put = await fetch(property, {
    method: 'PUT',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify('tissue'),
  })
  expect(put.ok, await put.clone().text()).toBe(true)
  await expect.poll(async () => (await fetch(property)).json(), { timeout: 10_000 }).toBe('tissue')
}
