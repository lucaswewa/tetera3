// The service for an end-to-end test (ADR-0022): tetera-server, as `npm run gen` builds it,
// started on a port the system picks, with its data in a folder of its own. Its port is named
// in the test's cookie, so the dev server sends the test's requests on to it (vite.config.ts).
// It stops with its test; a test that shows the client coming back stops it and starts it
// again. Only the processes it started are stopped.
import { test as base, type BrowserContext } from '@playwright/test'
import { spawn, type ChildProcess } from 'node:child_process'
import { existsSync } from 'node:fs'
import { mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { createInterface } from 'node:readline'

/** The server: TETERA_SERVER, or the one `npm run gen` and `cargo build` make. */
const SERVER =
  process.env.TETERA_SERVER ??
  join(
    process.env.CARGO_TARGET_DIR ?? resolve(import.meta.dirname, '..', '..', '..', 'target'),
    'debug',
    process.platform === 'win32' ? 'tetera-server.exe' : 'tetera-server',
  )

/** What the server prints on standard output once it serves (P1.00). */
const LISTENING = /^tetera-server: listening on http:\/\/(\S+):(\d+)\s*$/

/** The cookie that names a test's service to the dev server, by its port on 127.0.0.1. */
const COOKIE = 'tetera-service'

/** How long the server may take to say it serves: the bound of a failure, never a wait. */
const START_LIMIT = 30_000

/** The lines of its output kept, to say why it failed. */
const KEPT = 40

/** The API's root, which P1.00's last commit sets (ADR-0015, ADR-0021). */
export const API_PREFIX = '/api/v1'

/** A service of a test's own. */
export class Service {
  /** Where its data is kept, removed when it is disposed of. */
  readonly folder: string
  /** Whether it serves its API under `API_PREFIX`: not before P1.00's last commit. */
  prefixed = false
  readonly #config: string
  readonly #context: BrowserContext
  readonly #baseURL: string
  #process: ChildProcess | undefined
  #port: number | undefined
  #output: string[] = []

  private constructor(folder: string, config: string, context: BrowserContext, baseURL: string) {
    this.folder = folder
    this.#config = config
    this.#context = context
    this.#baseURL = baseURL
  }

  /**
   * A service, started, with `devices` in their roles (none by default), and named in
   * `context`'s cookie for the dev server at `baseURL`.
   */
  static async start(
    context: BrowserContext,
    baseURL: string,
    devices: Readonly<Record<string, string>> = {},
  ): Promise<Service> {
    if (!existsSync(SERVER)) {
      throw new Error(
        `there is no ${SERVER}: build it with \`cargo build -p tetera-server\` (\`npm run gen\` does), or name another in TETERA_SERVER`,
      )
    }
    const folder = await mkdtemp(join(tmpdir(), 'tetera-e2e-'))
    const config = join(folder, 'tetera.toml')
    const roles = Object.entries(devices).map(([role, kind]) => `${role} = ${JSON.stringify(kind)}`)
    await writeFile(
      config,
      [
        '[server]',
        'port = 0',
        '[data]',
        `root = '${folder}'`,
        '[log]',
        'filter = "warn"',
        'file = false',
        '[devices]',
        ...roles,
        '[web]',
        // No app: the dev server serves it.
        `root = '${join(folder, 'no-app')}'`,
        '',
      ].join('\n'),
    )
    const service = new Service(folder, config, context, baseURL)
    await service.restart()
    const document = (await (await fetch(`${service.url}/openapi.json`)).json()) as {
      paths: Record<string, unknown>
    }
    service.prefixed = Object.keys(document.paths).some((path) => path.startsWith(`${API_PREFIX}/`))
    return service
  }

  /** Its port, while it runs. */
  get port(): number {
    if (this.#port === undefined) throw new Error('the service isn’t running')
    return this.#port
  }

  /** Its address, while it runs: for asking it straight, not through the dev server. */
  get url(): string {
    return `http://127.0.0.1:${this.port}`
  }

  /** Whether it runs. */
  get running(): boolean {
    return this.#process !== undefined
  }

  /**
   * Starts it, if it isn't running, on a port the system picks, and names that port in the
   * test's cookie: to the page, the service went away and came back at the same address.
   */
  async restart(): Promise<void> {
    if (this.#process !== undefined) return
    const child = spawn(SERVER, ['--config', this.#config, '--port', '0'], {
      cwd: this.folder,
      stdio: ['ignore', 'pipe', 'pipe'],
      windowsHide: true,
    })
    this.#output = []
    const keep = (line: string) => {
      this.#output.push(line)
      if (this.#output.length > KEPT) this.#output.shift()
    }
    createInterface({ input: child.stderr }).on('line', keep)
    const port = await new Promise<number>((resolvePort, reject) => {
      const timer = setTimeout(() => {
        child.kill()
        reject(this.#failed(`it didn’t say it serves within ${START_LIMIT} ms`))
      }, START_LIMIT)
      createInterface({ input: child.stdout }).on('line', (line) => {
        keep(line)
        const listening = LISTENING.exec(line)
        if (listening === null) return
        clearTimeout(timer)
        resolvePort(Number(listening[2]))
      })
      child.once('error', (error) => {
        clearTimeout(timer)
        reject(this.#failed(`it couldn’t be started: ${error.message}`))
      })
      child.once('exit', (code) => {
        clearTimeout(timer)
        reject(this.#failed(`it ended with ${code} before it served`))
      })
    })
    this.#process = child
    this.#port = port
    await this.#context.addCookies([{ name: COOKIE, value: String(port), url: this.#baseURL }])
  }

  /** Stops it at once, as a service that fails would end, and waits until it has exited. */
  async stop(): Promise<void> {
    const child = this.#process
    if (child === undefined) return
    this.#process = undefined
    this.#port = undefined
    if (child.exitCode === null && child.signalCode === null) {
      const exited = new Promise((done) => child.once('exit', done))
      child.kill()
      await exited
    }
  }

  /** Stops it, and removes its data. */
  async dispose(): Promise<void> {
    await this.stop()
    await rm(this.folder, { recursive: true, force: true, maxRetries: 5 })
  }

  #failed(why: string): Error {
    return new Error(`tetera-server: ${why}. Its last lines:\n${this.#output.join('\n')}`)
  }
}

/** Fixtures: `service`, the test's own, with `serviceDevices` in their roles. */
interface Fixtures {
  /** The devices of the test's service, by role, as `[devices]` names them: none. */
  serviceDevices: Readonly<Record<string, string>>
  /** The test's service, started; stopped, and its data removed, after the test. */
  service: Service
}

/** The end-to-end tests' `test`, with a service of each test's own where it asks for one. */
export const test = base.extend<Fixtures>({
  serviceDevices: [{}, { option: true }],
  service: async ({ context, baseURL, serviceDevices }, use) => {
    if (baseURL === undefined)
      throw new Error('the tests have no baseURL: see playwright.config.ts')
    const service = await Service.start(context, baseURL, serviceDevices)
    try {
      await use(service)
    } finally {
      await service.dispose()
    }
  },
})

export { expect } from '@playwright/test'

/** Why a test that needs the API under /api/v1 is skipped until P1.00's last commit is in. */
export const UNPREFIXED =
  'the service serves its API at the root until P1.00’s last commit puts it under /api/v1'
