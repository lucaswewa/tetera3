// The three packages of Checkpoint B's fourth step (P2.19), each made with P2.13's kit as an
// author makes one, `tetera-kit pack <folder> --into <folder>`: a Rust extension's, the sample
// `ext-hello`; a Python extension's, the sample `py-threshold`; and a device library's, P2.25's
// fixture `ext-fixture-devices`, as a third party's would be. The Rust ones are packed with the
// libraries the workspace's build made, `--library`, as P2.13's own tests pack them, so that no
// test calls cargo; the Python one once uv says its lock is what its project asks for, with uv
// kept off the network, `UV_OFFLINE=1`, from what its cache holds, which the gates fill. Each is
// packed into a folder of its own, so that its package is the one file there.
import { execFile } from 'node:child_process'
import { existsSync, readdirSync } from 'node:fs'
import { mkdir, readFile } from 'node:fs/promises'
import { join } from 'node:path'
import { promisify } from 'node:util'
import { API_PREFIX, ROOT, built, expect, inTarget, type Service } from './harness.js'

/** The kit: TETERA_KIT, or the one the workspace's build makes. */
export const KIT = process.env.TETERA_KIT ?? built('tetera-kit')

/** An extension the step packs, and what the app then says of it. */
export interface Extension {
  /** Its folder, from the repository's root. */
  readonly folder: string
  /** Its crate's library, as the workspace's build names it, for a Rust extension. */
  readonly library?: string
  /** Its ID, name and version, as its manifest says. */
  readonly id: string
  readonly name: string
  readonly version: string
}

/** The Rust extension: the sample whose node multiplies by a gain, with a workflow. */
export const HELLO: Extension = {
  folder: join('extensions', 'samples', 'ext-hello'),
  library: 'ext_hello',
  id: 'org.tetera.samples.hello',
  name: 'Hello',
  version: '0.1.0',
}

/** The Python extension: the sample whose node keeps what is above a level, in the live view. */
export const THRESHOLD: Extension = {
  folder: join('extensions', 'samples', 'py-threshold'),
  id: 'org.tetera.samples.threshold',
  name: 'Threshold',
  version: '0.1.0',
}

/** The device library: P2.25's fixture, a camera, a stage and lights over the HAL's fakes. */
export const DEVICES: Extension = {
  folder: join('extensions', 'fixtures', 'ext-fixture-devices'),
  library: 'ext_fixture_devices',
  id: 'org.example.devices',
  name: 'Devices',
  version: '0.1.0',
}

/** The three, in the order the step uploads them. */
export const EXTENSIONS = [HELLO, THRESHOLD, DEVICES] as const

/** A library the workspace's build made, of `profile`'s, as this system names a crate's DLL. */
function libraryFile(crate: string, profile: string): string {
  const name =
    process.platform === 'win32'
      ? `${crate}.dll`
      : process.platform === 'darwin'
        ? `lib${crate}.dylib`
        : `lib${crate}.so`
  return inTarget(name, profile)
}

/**
 * `extension` packed by the kit into a folder of its own under `into`: its package's path. A Rust
 * extension takes its library from `profile`'s build, the debug build's unless the server
 * measured is the release build's. It fails, in the kit's own words, if the kit refuses it.
 */
export async function packed(
  extension: Extension,
  into: string,
  profile: 'debug' | 'release' = 'debug',
): Promise<string> {
  if (!existsSync(KIT)) {
    throw new Error(
      `there is no ${KIT}: build it with \`cargo build -p tetera-kit\` (\`cargo test --workspace\` does), or name another in TETERA_KIT`,
    )
  }
  const folder = join(into, extension.id)
  await mkdir(folder, { recursive: true })
  const args = ['pack', join(ROOT, extension.folder), '--into', folder]
  if (extension.library !== undefined) {
    const library = libraryFile(extension.library, profile)
    if (!existsSync(library)) {
      const build =
        profile === 'release'
          ? '`cargo build --release -p <its crate>`'
          : '`cargo test --workspace`'
      throw new Error(`there is no ${library}: the workspace's build makes it (${build})`)
    }
    args.push('--library', library)
  }
  await promisify(execFile)(KIT, args, {
    cwd: ROOT,
    windowsHide: true,
    env: { ...process.env, UV_OFFLINE: '1' },
  }).catch((error: { stderr?: string; message: string }) => {
    throw new Error(`the kit didn't pack ${extension.folder}: ${error.stderr ?? error.message}`)
  })
  const made = readdirSync(folder).filter((name) => name.endsWith('.tetx'))
  if (made.length !== 1)
    throw new Error(`the kit made ${made.join(', ') || 'nothing'} in ${folder}`)
  return join(folder, made[0] ?? '')
}

/**
 * The package `file` installed for the service's next start, uploaded straight to it as the page
 * uploads one (P2.17), as a script would.
 */
export async function installed(service: Service, file: string): Promise<void> {
  const answer = await fetch(`${service.url}${API_PREFIX}/extensions/packages`, {
    method: 'POST',
    headers: { 'content-type': 'application/octet-stream' },
    body: await readFile(file),
  })
  expect(answer.ok, await answer.clone().text()).toBe(true)
}
