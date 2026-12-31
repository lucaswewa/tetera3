// The service for an end-to-end test (ADR-0022): tetera-server, as `npm run gen` builds it, or
// for a test that asks for the sample extensions, tetera-server-samples (P1.00's notes). It is
// started on a port the system picks, with its data in a folder of its own. Its port is named
// in the test's cookie, so the dev server sends the test's requests on to it (vite.config.ts).
// It stops with its test; a test that shows the client coming back stops it and starts it
// again. Only the processes it started are stopped. It computes on the CPU, as the server's own
// tests do, unless the test run asks for the GPU with TETERA_CUDA=1, or is Checkpoint A's
// baseline or soak, which measure the machine as it is. In every run it leaves the host unread,
// TETERA_HOST_HEALTH=0, and makes every power action a dry run, `[power] dry_run = true`
// (P2.16): no test's verdict depends on how loaded the machine is, and none can power it off.
//
// A test that asks for the token has a service that asks every caller for it, on loopback, as a
// service on the lab's network does (ADR-0033): `[network] token = true`. The service makes the
// token in its data root as it first starts, keeps it there across restarts, and the test reads it
// there, as an administrator does.
//
// Every service starts with nothing calibrated, where the calibration wizard (P3.09) would open
// by itself over the test's page: the test's pages are kept from that unless the test says
// otherwise, by this browser's `tetera.calibration-wizard` set to `off` before each loads, if it
// isn't set already (web/src/features/calibration-wizard/wizard.ts).
import { test as base, type BrowserContext } from '@playwright/test'
import { spawn, type ChildProcess } from 'node:child_process'
import { existsSync } from 'node:fs'
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { createInterface } from 'node:readline'

/** Where cargo builds: CARGO_TARGET_DIR, or the workspace's `target`. */
const TARGET =
  process.env.CARGO_TARGET_DIR ?? resolve(import.meta.dirname, '..', '..', '..', 'target')

/** The binary `name`, as `cargo build` makes it on this system. */
function built(name: string): string {
  return join(TARGET, 'debug', process.platform === 'win32' ? `${name}.exe` : name)
}

/** A server's binary: its name, where it is, and how a test that finds none makes it. */
interface Server {
  readonly name: string
  readonly path: string
  readonly made: string
}

/**
 * The key and value that keep the calibration wizard from opening by itself, as the app's
 * `OPENS_BY_ITSELF` and `OFF` are (web/src/features/calibration-wizard/wizard.ts).
 */
const WIZARD = ['tetera.calibration-wizard', 'off'] as const

/**
 * Keeps the wizard from opening by itself on the page, unless the page's storage says already
 * whether it may: run before each document loads, where a blank one has no storage to keep it in.
 */
function putOffTheWizard([key, off]: readonly [string, string]): void {
  try {
    if (localStorage.getItem(key) === null) localStorage.setItem(key, off)
  } catch {
    // A document with no storage of its own, as `about:blank`, opens no wizard.
  }
}

/** The server: TETERA_SERVER, or the one `npm run gen` and `cargo build` make. */
const SERVER: Server = {
  name: 'tetera-server',
  path: process.env.TETERA_SERVER ?? built('tetera-server'),
  made: 'build it with `cargo build -p tetera-server` (`npm run gen` does), or name another in TETERA_SERVER',
}

/**
 * The server with the sample extensions (P1.29), for a test that asks for them:
 * TETERA_SERVER_SAMPLES, or the one `gate pr` builds in its step "the server with the samples".
 */
const SERVER_SAMPLES: Server = {
  name: 'tetera-server-samples',
  path: process.env.TETERA_SERVER_SAMPLES ?? built('tetera-server-samples'),
  made: 'build it with `cargo build -p tetera-server --features samples --bin tetera-server-samples` (`gate pr` does), or name another in TETERA_SERVER_SAMPLES',
}

/** What the server prints on standard output once it serves (P1.00). */
const LISTENING = /^tetera-server: listening on http:\/\/(\S+):(\d+)\s*$/

/** The cookie that names a test's service to the dev server, by its port on 127.0.0.1. */
const COOKIE = 'tetera-service'

/**
 * How long the server may take to say it serves: the bound of a failure, never a wait. It makes a
 * Python extension's environment before it serves, which took past 30 s while sessions built
 * beside it (P1.10's notes, "The start's limit, under load").
 */
const START_LIMIT = 90_000

/** The lines of its output kept, to say why it failed. */
const KEPT = 40

/** The API's root: the server's `tetera_api_core::API_PREFIX` (ADR-0015, ADR-0021). */
export const API_PREFIX = '/api/v1'

/** Whether `value` turns a switch on, as the server reads one: `1`, `true`, `yes` or `on`. */
function on(value: string | undefined): boolean {
  return ['1', 'true', 'yes', 'on'].includes(value?.trim().toLowerCase() ?? '')
}

/** Whether the test run asks for the GPU: TETERA_CUDA=1, as for the server's own tests. */
export function gpuAsked(): boolean {
  return on(process.env.TETERA_CUDA)
}

/**
 * Whether the test run measures the machine as it is: Checkpoint A's baseline or its soak
 * (P1.30), TETERA_BASELINE=1 or TETERA_SOAK=1, each read as its test reads it. They record what
 * the server computes on, and the GPU's memory.
 */
export function measuring(): boolean {
  return process.env.TETERA_BASELINE === '1' || process.env.TETERA_SOAK === '1'
}

/**
 * The server's environment, as it starts: the tests', with TETERA_FORCE_CPU=1 unless the test
 * run asks for the GPU (CLAUDE.md, "Tests") or measures the machine. On the GPU, every start makes
 * a CUDA context and compiles the simulator's kernels into its data root's empty cache, through
 * NVIDIA's driver and NVRTC, which end the process when memory runs short as they work: the
 * driver with an access violation, saying nothing, and NVRTC with "LLVM ERROR: out of memory"
 * (P1.10's notes). And in every run TETERA_HOST_HEALTH=0, which leaves the host unread: the
 * status would otherwise judge the machine's disk and memory, and be Degraded while other work
 * fills it (P2.16). The status's own tests read the host through fakes.
 */
export function serverEnvironment(): NodeJS.ProcessEnv {
  const environment =
    gpuAsked() || measuring() ? process.env : { ...process.env, TETERA_FORCE_CPU: '1' }
  return { ...environment, TETERA_HOST_HEALTH: '0' }
}

/** Where a service that asks for the token keeps it, in its data root (ADR-0033). */
export const TOKEN_FILE = join('network', 'token.txt')

/** A service of a test's own. */
export class Service {
  /** Where its data is kept, removed when it is disposed of. */
  readonly folder: string
  /** Whether it asks every caller for its token. */
  readonly asksForToken: boolean
  readonly #server: Server
  readonly #config: string
  readonly #context: BrowserContext
  readonly #baseURL: string
  #process: ChildProcess | undefined
  #port: number | undefined
  #token: string | undefined
  #output: string[] = []
  /** What each pattern a test watches for found in its output, across its starts. */
  readonly #watched = new Map<RegExp, string[]>()

  private constructor(
    server: Server,
    folder: string,
    config: string,
    context: BrowserContext,
    baseURL: string,
    asksForToken: boolean,
  ) {
    this.#server = server
    this.folder = folder
    this.#config = config
    this.#context = context
    this.#baseURL = baseURL
    this.asksForToken = asksForToken
  }

  /**
   * A service, started, with `devices` in their roles (none by default), and named in
   * `context`'s cookie for the dev server at `baseURL`: the plain server, or with `samples`,
   * the server with the sample extensions; asking every caller for its token with `token`.
   */
  static async start(
    context: BrowserContext,
    baseURL: string,
    devices: Readonly<Record<string, string>> = {},
    {
      samples = false,
      token = false,
    }: { readonly samples?: boolean; readonly token?: boolean } = {},
  ): Promise<Service> {
    const server = samples ? SERVER_SAMPLES : SERVER
    if (!existsSync(server.path)) {
      throw new Error(`there is no ${server.path}: ${server.made}`)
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
        // On loopback, as every test's service is: the token only if it is asked for.
        ...(token ? ['[network]', 'token = true'] : []),
        '[web]',
        // No app: the dev server serves it.
        `root = '${join(folder, 'no-app')}'`,
        // No test restarts the service or powers the PC off (P2.16).
        '[power]',
        'dry_run = true',
        '',
      ].join('\n'),
    )
    const service = new Service(server, folder, config, context, baseURL, token)
    await context.addInitScript(putOffTheWizard, WIZARD)
    await service.restart()
    return service
  }

  /**
   * The token it asks every caller for, as its file in the data root holds it: read there as it
   * started, as an administrator reads it. Only for a service that asks for one.
   */
  get token(): string {
    if (this.#token === undefined) throw new Error('the service asks for no token')
    return this.#token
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
   * The lines of its output that match `pattern` from now on, across its starts: the array is
   * filled as it says them. It logs warnings and errors (`[log] filter`), such as teta-wot's
   * broker's for each notification it drops.
   */
  watch(pattern: RegExp): readonly string[] {
    const found = this.#watched.get(pattern) ?? []
    this.#watched.set(pattern, found)
    return found
  }

  /**
   * Starts it, if it isn't running, on a port the system picks, and names that port in the
   * test's cookie: to the page, the service went away and came back at the same address. It is
   * the server it was started as, with the samples or without.
   */
  async restart(): Promise<void> {
    if (this.#process !== undefined) return
    const child = spawn(this.#server.path, ['--config', this.#config, '--port', '0'], {
      cwd: this.folder,
      stdio: ['ignore', 'pipe', 'pipe'],
      windowsHide: true,
      env: serverEnvironment(),
    })
    this.#output = []
    const keep = (line: string) => {
      this.#output.push(line)
      if (this.#output.length > KEPT) this.#output.shift()
      for (const [pattern, found] of this.#watched) if (pattern.test(line)) found.push(line)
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
    // Made before the server listens (ADR-0033), and the same at each start after.
    if (this.asksForToken) {
      this.#token = (await readFile(join(this.folder, TOKEN_FILE), 'utf8')).trim()
    }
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
    return new Error(`${this.#server.name}: ${why}. Its last lines:\n${this.#output.join('\n')}`)
  }
}

/**
 * Fixtures: `service`, the test's own, with `serviceDevices` in their roles, the sample
 * extensions if `serviceSamples` asks for them, and its token if `serviceToken` does.
 */
interface Fixtures {
  /** The devices of the test's service, by role, as `[devices]` names them: none. */
  serviceDevices: Readonly<Record<string, string>>
  /**
   * Whether the test's service has the sample extensions (P1.29): tetera-server-samples in
   * place of the plain server. Not by default.
   */
  serviceSamples: boolean
  /**
   * Whether the test's service asks every caller for its token, as on the lab's network
   * (ADR-0033). Not by default, as on loopback.
   */
  serviceToken: boolean
  /** The test's service, started; stopped, and its data removed, after the test. */
  service: Service
}

/** The end-to-end tests' `test`, with a service of each test's own where it asks for one. */
export const test = base.extend<Fixtures>({
  serviceDevices: [{}, { option: true }],
  serviceSamples: [false, { option: true }],
  serviceToken: [false, { option: true }],
  service: async ({ context, baseURL, serviceDevices, serviceSamples, serviceToken }, use) => {
    if (baseURL === undefined)
      throw new Error('the tests have no baseURL: see playwright.config.ts')
    const service = await Service.start(context, baseURL, serviceDevices, {
      samples: serviceSamples,
      token: serviceToken,
    })
    try {
      await use(service)
    } finally {
      await service.dispose()
    }
  },
})

export { expect } from '@playwright/test'
