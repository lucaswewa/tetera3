// Datasets for the Gallery's end-to-end tests (P1.27), and the viewer's (P4.09). The test kit's
// `tetera-testkit-seed` writes a seed's datasets into a test's data root with the server's own
// store, at the seed's times, and says each one's ID. A store's folder is opened by one store at
// a time, so the test's service, P1.10's, is stopped while it runs, then started again on the
// same data root.
import { execFile } from 'node:child_process'
import { existsSync } from 'node:fs'
import { writeFile } from 'node:fs/promises'
import { join, resolve } from 'node:path'
import { promisify } from 'node:util'
import type { Service } from '../../api/service.js'

/** The seeding bin: TETERA_SEED, or the one the workspace's build makes. */
const SEED =
  process.env.TETERA_SEED ??
  join(
    process.env.CARGO_TARGET_DIR ?? resolve(import.meta.dirname, '..', '..', '..', '..', 'target'),
    'debug',
    process.platform === 'win32' ? 'tetera-testkit-seed.exe' : 'tetera-testkit-seed',
  )

/** A pixel format, as the store names it. */
export type Format =
  | { kind: 'mono8' | 'rgb8' | 'rgb16' }
  | { kind: 'mono16'; significant_bits: number }
  | { kind: 'bayer8'; pattern: 'RGGB' | 'GRBG' | 'GBRG' | 'BGGR' }
  | { kind: 'bayer16'; pattern: 'RGGB' | 'GRBG' | 'GBRG' | 'BGGR'; significant_bits: number }

/** A dataset's kind. */
export type Kind = 'capture' | 'burst' | 'stack' | 'scan' | 'sequence' | 'result'

/** A dataset to seed, as the bin reads it (`crates/tetera-testkit/src/bin/seed.rs`). */
export interface Seeded {
  /** When it was begun, in RFC 3339. */
  at: string
  /** What it holds: its spec, as the store reads it. */
  spec: {
    name: string
    kind: Kind
    shape?: { format: Format; width: number; height: number }
    planned?: number
    workflow?: string
  }
  /** For a result, the dataset of the seed it was derived from, by its number. */
  from?: number
  project?: string
  frames?: number
  seconds?: number
  record?: Record<string, unknown>
  exposure_ms?: number
  thumbnail?: boolean
  previews?: boolean
  artifacts?: { artifact: { name: string; kind: string; media_type: string }; text: string }[]
  /** A stitched image's picture, its deep-zoom pyramid written as `stitch` writes one (P4.04). */
  pyramid?: { width: number; height: number }
  incomplete?: string
}

/** What the bin says of each dataset it wrote (`crates/tetera-testkit/src/bin/seed.rs`). */
const WROTE = /^tetera-testkit-seed: wrote (\S+) (\S+) "(.*)"$/

/**
 * `datasets` written into `service`'s data root, the oldest first, the service started again:
 * each one's ID, by its name.
 */
export async function seed(
  service: Service,
  datasets: readonly Seeded[],
): Promise<Map<string, string>> {
  if (!existsSync(SEED)) {
    throw new Error(
      `there is no ${SEED}: build it with \`cargo build -p tetera-testkit --bin tetera-testkit-seed\` (\`cargo test --workspace\` does), or name another in TETERA_SEED`,
    )
  }
  const file = join(service.folder, 'seed.json')
  await writeFile(file, JSON.stringify({ datasets }))
  await service.stop()
  // A seed it can't write fails the test, with the bin's own words.
  const { stdout } = await promisify(execFile)(SEED, [service.folder, file], { windowsHide: true })
  await service.restart()
  const ids = new Map<string, string>()
  for (const line of stdout.split(/\r?\n/)) {
    const [, id, , name] = WROTE.exec(line) ?? []
    if (id !== undefined && name !== undefined) ids.set(JSON.parse(`"${name}"`) as string, id)
  }
  return ids
}
