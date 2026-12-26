// Packages for the Extensions section's end-to-end tests (P2.17). The test kit's
// `tetera-testkit-seed` makes each with P2.09's writer, the bytes an extension's build would
// give: a manifest, and a fixture's library, which the bin finds beside itself as the gates
// build it. A package to upload is written into the test's own folder, with the service
// running: the bin touches nothing else. One installed before a start is installed as an upload
// is, into the data root's packages, which one process holds at a time, so the test's service
// is stopped while the bin runs, then started again on the same data root.
import { execFile } from 'node:child_process'
import { existsSync } from 'node:fs'
import { mkdir, writeFile } from 'node:fs/promises'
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

/** The numbers fixture's extension (P2.10), as its manifest names it. */
export const NUMBERS = 'org.example.numbers'

/** The extension of the fixture built for ABI 2, which a start refuses. */
export const ABI_TWO = 'org.example.abi'

/** The nodes the numbers fixture's library registers, as its manifest must say. */
const NUMBERS_NODES = [
  'numbers.add',
  'numbers.fail',
  'numbers.panic',
  'numbers.scale',
  'numbers.sum',
  'numbers.tally',
]

/** A file of a package, as the bin reads it: its text, or the library a crate builds. */
interface PackageFile {
  readonly name: string
  readonly text?: string
  readonly library?: string
}

/** A package, as the bin reads it (`crates/tetera-testkit/src/bin/seed.rs`). */
interface Packaged {
  readonly files: readonly PackageFile[]
  readonly to?: string
  readonly install?: boolean
}

/** What an extension is, for its manifest. */
export interface Extension {
  readonly id: string
  readonly name: string
  readonly version: string
  /** The fixture's crate whose library it holds. */
  readonly fixture: string
  readonly nodes: readonly string[]
}

/** The numbers fixture's extension at `version`. */
export const numbers = (version = '0.1.0'): Extension => ({
  id: NUMBERS,
  name: 'Numbers',
  version,
  fixture: 'ext-fixture-numbers',
  nodes: NUMBERS_NODES,
})

/** The ABI 2 fixture's, which its loader refuses where this Tetera loads ABI 1. */
export const abiTwo = (): Extension => ({
  id: ABI_TWO,
  name: 'ABI two',
  version: '0.1.0',
  fixture: 'ext-fixture-abi2',
  nodes: ['abi.two'],
})

/** The library's file name, as a crate builds it on this system, in the package's `lib`. */
function libraryOf(fixture: string): string {
  const base = fixture.replaceAll('-', '_')
  const file =
    process.platform === 'win32'
      ? `${base}.dll`
      : process.platform === 'darwin'
        ? `lib${base}.dylib`
        : `lib${base}.so`
  return `lib/${file}`
}

/** `extension`'s package, as P2.14's tests package the fixtures, with `extra` files. */
function packaged(
  extension: Extension,
  more: Partial<Packaged> = {},
  extra: readonly PackageFile[] = [],
): Packaged {
  const library = libraryOf(extension.fixture)
  const manifest = [
    '[extension]',
    `id = ${JSON.stringify(extension.id)}`,
    `name = ${JSON.stringify(extension.name)}`,
    'publisher = "Example"',
    `version = ${JSON.stringify(extension.version)}`,
    'license = "MIT OR Apache-2.0"',
    'description = "Nodes on numbers and tables, run across ABI 1."',
    'extension_api = "^1.0.0-alpha.2"',
    '',
    '[extension.provides]',
    `nodes = ${JSON.stringify(extension.nodes)}`,
    '',
    '[rust]',
    `library = ${JSON.stringify(library)}`,
    '',
  ].join('\n')
  return {
    files: [
      { name: 'manifest.toml', text: manifest },
      { name: library, library: extension.fixture },
      ...extra,
    ],
    ...more,
  }
}

let seeds = 0

/** The bin run on `service`'s data root with `packages`; it fails the test in its own words. */
async function run(service: Service, packages: readonly Packaged[]): Promise<void> {
  if (!existsSync(SEED)) {
    throw new Error(
      `there is no ${SEED}: build it with \`cargo build -p tetera-testkit --bin tetera-testkit-seed\` (\`cargo test --workspace\` does), or name another in TETERA_SEED`,
    )
  }
  const file = join(service.folder, `packages-${++seeds}.json`)
  await writeFile(file, JSON.stringify({ packages }))
  await promisify(execFile)(SEED, [service.folder, file], { windowsHide: true })
}

/** What else a package file holds, and its name. */
export interface Made {
  /** Its file's name; else the extension's, and its version. */
  readonly name?: string
  /** A text file it holds besides, as `readme.txt`, which makes another package of the same. */
  readonly readme?: string
}

/**
 * `extension`'s package, written in a folder of `service`'s own, removed with it, as a file a
 * person would choose to upload; the path to it.
 */
export async function packageFile(
  service: Service,
  extension: Extension,
  { name, readme }: Made = {},
): Promise<string> {
  const folder = join(service.folder, 'made')
  await mkdir(folder, { recursive: true })
  const to = join(
    folder,
    name ?? `${extension.name.toLowerCase().replaceAll(' ', '-')}-${extension.version}.tetx`,
  )
  const extra = readme === undefined ? [] : [{ name: 'readme.txt', text: readme }]
  await run(service, [packaged(extension, { to }, extra)])
  return to
}

/** `extensions` installed into `service`'s data root before it starts again, as an upload is. */
export async function installed(service: Service, ...extensions: Extension[]): Promise<void> {
  await service.stop()
  await run(
    service,
    extensions.map((extension) => packaged(extension, { install: true })),
  )
  await service.restart()
}
