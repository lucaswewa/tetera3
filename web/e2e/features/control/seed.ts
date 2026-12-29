// Settings kept in a test's data root for the Control tab's end-to-end tests (P3.10): the
// simulated camera's mount, and the camera–stage mapping's record, as a run of the server's
// `camera_stage_mapping` wrote it (mapping.json). The test kit's `tetera-testkit-seed` keeps them
// with the server's own settings store, as they are given (P3.00). A data root is opened by one
// server at a time, so the test's service is stopped while it runs, then started again on the
// same data root.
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

/** An owner's settings, as the store keeps them. */
export interface Kept {
  /** Whose they are, such as `calibration.camera_stage_mapping`. */
  readonly owner: string
  /** The version they are in, as their reader knows it. */
  readonly version: number
  /** Their values: for a calibration, its record. */
  readonly values: Record<string, unknown>
}

/** The mapping's owner, as ADR-0039 names it. */
export const MAPPING = 'calibration.camera_stage_mapping'

/**
 * The simulated camera turned a third of the way to a right angle on its mount and mirrored, its
 * pixel a little smaller than its nominal, as P3.02's kit test turns it: a mapping that is more
 * than a scale, so a move the wrong way round shows.
 */
export const TURNED: Kept = {
  owner: 'device.sim-camera',
  version: 1,
  values: { mount_rotation_deg: 30, mount_flipped: true, magnification_factor: 0.988 },
}

/** The mapping's record a run of `camera_stage_mapping` wrote on the camera `TURNED`. */
export async function measured(): Promise<Kept> {
  const file = new URL('mapping.json', import.meta.url)
  return {
    owner: MAPPING,
    version: 1,
    values: JSON.parse(await readFile(file, 'utf8')) as Record<string, unknown>,
  }
}

/** `settings` kept in `service`'s data root, in place of what was, the service started again. */
export async function keep(service: Service, settings: readonly Kept[]): Promise<void> {
  if (!existsSync(SEED)) {
    throw new Error(
      `there is no ${SEED}: build it with \`cargo build -p tetera-testkit --bin tetera-testkit-seed\` (\`cargo test --workspace\` does), or name another in TETERA_SEED`,
    )
  }
  const file = join(service.folder, 'settings-seed.json')
  await writeFile(file, JSON.stringify({ settings }))
  await service.stop()
  // A seed it can't keep fails the test, with the bin's own words.
  await promisify(execFile)(SEED, [service.folder, file], { windowsHide: true })
  await service.restart()
}

/** An invocation's record, as far as these tests read it. */
export interface Invocation {
  readonly id: string
  readonly status: string
  readonly output?: unknown
  readonly error?: unknown
}

/** Invokes `action` of `thing` with `input`, straight, as a script would: its record, begun. */
export async function begin(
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
  if (started.status !== 201) {
    throw new Error(`${thing}/${action}: ${started.status} ${await started.text()}`)
  }
  return (await started.json()) as Invocation
}

/** `record` read again, as its invocation stands now. */
export async function reread(service: Service, record: Invocation): Promise<Invocation> {
  const answer = await fetch(`${service.url}${API_PREFIX}/action_invocations/${record.id}`)
  return (await answer.json()) as Invocation
}

/** Whether an invocation of this status has ended. */
export const over = (status: string) => status !== 'pending' && status !== 'running'

/** What `service` keeps for `owner`, as the `settings` Thing reads it, asked straight. */
export async function kept(service: Service, owner: string): Promise<unknown> {
  let record = await begin(service, 'settings', 'read', { owner })
  // A read of the store answers at once: a few polls at most.
  for (let polls = 0; !over(record.status) && polls < 100; polls += 1) {
    record = await reread(service, record)
  }
  if (record.status !== 'completed') {
    throw new Error(`settings’ read of ${owner}: ${JSON.stringify(record)}`)
  }
  return record.output
}
