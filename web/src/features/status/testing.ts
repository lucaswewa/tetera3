// P1.18's system Things, faked, for the unit tests of the status indicator, the Logging tab and
// the About tab (P1.21), on P1.10's fake service (src/api/testing.ts): `system`, `status`, `logs`
// and `extensions`, described as teta-wot describes them, their values as a test sets them; the
// log's ring, paged and filtered as P1.18's `search` pages it, and its `record` event, which a
// test logs to; a service that starts a new run; and a component mounted as the app has it, with
// Pinia, the fake service's client and the shell's shortcuts. P2.18 added statuses with the
// host's checks and the extensions' health, as P2.16 says them.
import { createPinia, setActivePinia } from 'pinia'
import { createApp, defineComponent, h, reactive, type Component } from 'vue'
import {
  Client,
  provideClient,
  useConnectionStore,
  type DataOf,
  type InputOf,
  type OutputOf,
  type ValueOf,
} from '../../api'
import {
  ROOT,
  describeThing,
  fakeServer,
  invocationRecord,
  json,
  problem,
  type FakeEventStream,
  type FakeServer,
  type FakeThing,
  type Received,
} from '../../api/testing'
import { provideShortcuts } from '../../app/shortcuts'
import type { Status } from './levels'

/** A record of the log, as P1.18's `record` event and `search` give it. */
export type Entry = DataOf<'logs', 'record'>

/** What `search` is asked. */
export type Query = InputOf<'logs', 'search'>

/** A page of the log. */
export type LogPage = OutputOf<'logs', 'search'>

/** One of the log's files. */
export type LogFile = ValueOf<'logs', 'files'>[number]

/** The levels, least severe first, as P1.18 has them. */
const SEVERITY = ['trace', 'debug', 'info', 'warn', 'error'] as const

/** The Things it can serve. */
export type SystemThing = 'system' | 'status' | 'logs' | 'extensions'

/** `system`'s properties, as P1.18 serves them. */
export interface SystemValues {
  hostname: ValueOf<'system', 'hostname'>
  version: ValueOf<'system', 'version'>
  extension_api: ValueOf<'system', 'extension_api'>
  windows: ValueOf<'system', 'windows'>
  gpus: ValueOf<'system', 'gpus'>
  backend: ValueOf<'system', 'backend'>
  data_root: ValueOf<'system', 'data_root'>
  port: ValueOf<'system', 'port'>
  started: ValueOf<'system', 'started'>
  uptime: ValueOf<'system', 'uptime'>
}

/** A laptop like the owner's: CUDA on its RTX 3070 Ti, beside the processor's own graphics. */
export const LAPTOP: Readonly<SystemValues> = {
  hostname: 'LAB-MICROSCOPE-2',
  version: '0.1.0',
  extension_api: '1.0.0-alpha.2',
  windows: { name: 'Windows 11 Pro', release: '26H2', build: '26300.10251' },
  gpus: [
    {
      name: 'Intel(R) UHD Graphics',
      vendor: 'Intel Corporation',
      driver: '31.0.101.5186',
      memory_bytes: 1_073_741_824,
    },
    {
      name: 'NVIDIA GeForce RTX 3070 Ti Laptop GPU',
      vendor: 'NVIDIA',
      driver: '32.0.15.6094',
      memory_bytes: 8_589_934_592,
    },
  ],
  backend: {
    name: 'cuda',
    why:
      'CUDA on the NVIDIA GeForce RTX 3070 Ti Laptop GPU, device 0: compute capability 8.6, ' +
      '8 GiB, a driver of CUDA 12.7, NVRTC 12.6 compiling for sm_86',
  },
  data_root: 'C:\\ProgramData\\Tetera',
  port: 5000,
  started: '2026-12-23T09:00:00Z',
  uptime: 3_600_000,
}

/** A gate's machine: no graphics card it can use, so the processor computes. */
export const GATE: Readonly<SystemValues> = {
  ...LAPTOP,
  hostname: 'BUILD-07',
  gpus: [],
  backend: {
    name: 'cpu',
    why: 'the CPU, as no CUDA driver loads: none of cuda.dll, nvcuda.dll loads',
  },
  port: null,
}

/** A status, healthy unless told: the simulated stage and camera, nothing running. */
export function healthy(parts: Partial<Status> = {}): Status {
  return {
    level: 'healthy',
    devices: [
      {
        role: 'stage',
        kind: 'sim-stage',
        level: 'healthy',
        reasons: [],
        since: '2026-12-23T09:00:00Z',
      },
      {
        role: 'camera',
        kind: 'sim-camera',
        level: 'healthy',
        reasons: [],
        since: '2026-12-23T09:00:00Z',
      },
    ],
    jobs: [],
    lock: { holder: null, waiting: [] },
    at: '2026-12-23T09:00:00Z',
    ...parts,
  }
}

/** The status with the camera disconnected: Degraded, saying why. */
export function cameraGone(at = '2026-12-23T09:05:00Z'): Status {
  const status = healthy({ level: 'degraded', at })
  return {
    ...status,
    devices: status.devices.map((device) =>
      device.role === 'camera'
        ? { ...device, level: 'degraded', reasons: ['disconnected: the cable came out'], since: at }
        : device,
    ),
  }
}

/** The status with the stage in alarm: a Fault, saying why. */
export function stageInAlarm(at = '2026-12-23T09:06:00Z'): Status {
  const status = healthy({ level: 'fault', at })
  return {
    ...status,
    devices: status.devices.map((device) =>
      device.role === 'stage'
        ? { ...device, level: 'fault', reasons: ['in alarm: home it to clear it'], since: at }
        : device,
    ),
  }
}

/** Why the host isn't read on the servers the tests start, as P2.16 says it. */
export const HOST_UNREAD =
  "`TETERA_HOST_HEALTH` is `0`, as on the servers the tests start: the data root's disk, the " +
  "memory and the GPU aren't checked"

/** One of the host's checks. */
type HostCheck = NonNullable<Status['host']>[number]

/** The laptop's checks as P2.16 reads them, each healthy: its disk, its memory and its GPU. */
export const HOST: readonly HostCheck[] = [
  {
    check: 'disk',
    level: 'healthy',
    reasons: [],
    reading: 'C:\\ProgramData\\Tetera: 151.3 GiB free of 451.9 GiB',
    since: '2026-12-23T09:00:00Z',
  },
  {
    check: 'memory',
    level: 'healthy',
    reasons: [],
    reading: '9.8 GiB of 15.7 GiB free; 12.4 GiB of the 24.7 GiB commit limit left',
    since: '2026-12-23T09:00:00Z',
  },
  {
    check: 'gpu',
    level: 'healthy',
    reasons: [],
    reading: 'NVIDIA GeForce RTX 3070 Ti Laptop GPU: 54 °C, 1210 of 8192 MiB in use',
    since: '2026-12-23T09:00:00Z',
  },
]

/** The status with the host read, healthy unless told, and the extensions loaded. */
export function hostRead(parts: Partial<Status> = {}): Status {
  return healthy({
    host: [...HOST],
    host_unread: null,
    extensions: { level: 'healthy', reasons: [], loaded: 6 },
    ...parts,
  })
}

/** The status with `check` at `level`, for `reasons` read as `reading`, the instrument at it. */
function checked(
  check: HostCheck['check'],
  level: Status['level'],
  reading: string,
  reasons: string[],
  at: string,
): Status {
  return hostRead({
    level,
    at,
    host: HOST.map((one) =>
      one.check === check ? { ...one, level, reading, reasons, since: at } : one,
    ),
  })
}

/** The status with the data root's disk low: Degraded, saying why. */
export function diskLow(at = '2026-12-23T09:07:00Z'): Status {
  const reading = 'C:\\ProgramData\\Tetera: 4.2 GiB free of 451.9 GiB'
  return checked('disk', 'degraded', reading, [`${reading}, low`], at)
}

/** The status with the memory nearly gone: a Fault, saying why. */
export function memoryGone(at = '2026-12-23T09:08:00Z'): Status {
  const reading = '0.4 GiB of 15.7 GiB free; 3.1 GiB of the 24.7 GiB commit limit left'
  return checked('memory', 'fault', reading, ['memory nearly gone: 0.4 GiB of 15.7 GiB free'], at)
}

/** The status with the GPU warm: Degraded, saying why. */
export function gpuWarm(at = '2026-12-23T09:09:00Z'): Status {
  const reading = 'NVIDIA GeForce RTX 3070 Ti Laptop GPU: 86 °C, 7020 of 8192 MiB in use'
  return checked(
    'gpu',
    'degraded',
    reading,
    ['86 °C, warm', 'memory nearly full: 7020 of 8192 MiB in use'],
    at,
  )
}

/** The status with an extension refused as this start loaded them: Degraded, saying why. */
export function extensionRefused(at = '2026-12-23T09:10:00Z'): Status {
  return hostRead({
    level: 'degraded',
    at,
    extensions: {
      level: 'degraded',
      reasons: [
        '`org.example.focus` 1.2.0 was refused by its manifest guard: it asks for extension ' +
          'API ^2.0.0, and this server offers 1.0.0-alpha.2',
      ],
      loaded: 5,
    },
  })
}

/** The extensions the server installs, as P1.18's `extensions` lists them, in part. */
export const EXTENSIONS: ValueOf<'extensions', 'extensions'> = [
  {
    id: 'tetera.sim-stage',
    name: 'The simulated stage',
    version: '0.1.0',
    extension_api: '^1.0.0-alpha.2',
  },
  {
    id: 'tetera.sim-camera',
    name: 'The simulated camera',
    version: '0.1.0',
    extension_api: '^1.0.0-alpha.2',
  },
]

/** What the registries hold, in part. */
export const REGISTERED: ValueOf<'extensions', 'registered'> = [
  { what: 'device', id: 'sim-camera', by: 'tetera.sim-camera' },
  { what: 'device', id: 'sim-stage', by: 'tetera.sim-stage' },
  { what: 'node', id: 'tetera.debayer', version: '1.0.0', by: 'tetera.nodes-stock' },
]

/** What a record says beyond its level, target and message. */
export interface RecordParts {
  readonly fields?: Record<string, string>
  /** The invocation it was logged in, with its Thing and action if they are known. */
  readonly invocation?: readonly [id: string, thing?: string, action?: string]
  /** When, in RFC 3339: a second after the record before, unless told. */
  readonly time?: string
}

/** Whether `entry` is one that `query` asks for, as P1.18's ring matches them. */
function matches(entry: Entry, query: Query): boolean {
  if (query.level != null && SEVERITY.indexOf(entry.level) < SEVERITY.indexOf(query.level)) {
    return false
  }
  const { target, invocation, since, until } = query
  if (target != null && entry.target !== target && !entry.target.startsWith(`${target}::`)) {
    return false
  }
  if (invocation != null && entry.invocation !== invocation) return false
  if (since != null && entry.time < since) return false
  if (until != null && entry.time > until) return false
  if (query.text != null) {
    const text = query.text.toLowerCase()
    const said = [entry.message, ...Object.entries(entry.fields ?? {}).flat()]
    if (!said.some((part) => part.toLowerCase().includes(text))) return false
  }
  return true
}

/**
 * P1.18's `search` over `entries`, oldest first: after `after`, the oldest that match, going on;
 * otherwise the newest that match before `before`, or of all, going back; oldest first either way.
 */
export function search(entries: readonly Entry[], query: Query, lastSeq: number): LogPage {
  const { after, before } = query
  const limit = Math.min(query.limit ?? 200, 1000)
  const matching = entries.filter(
    (entry) =>
      (after == null || entry.seq > after) &&
      (before == null || entry.seq < before) &&
      matches(entry, query),
  )
  const found = after == null ? matching.slice(-limit) : matching.slice(0, limit)
  return { entries: found, more: matching.length > limit, last_seq: lastSeq }
}

/** Each Thing's affordances, as P1.18 declares them. */
const DESCRIBED: Readonly<Record<SystemThing, FakeThing>> = {
  system: {
    properties: Object.fromEntries(Object.keys(LAPTOP).map((key) => [key, { readOnly: true }])),
  },
  status: {
    properties: {
      status: { type: 'object', readOnly: true },
      level: { type: 'string', readOnly: true },
    },
    events: { changed: { data: { type: 'object' } } },
  },
  logs: {
    properties: {
      ring: { type: 'object', readOnly: true },
      files: { type: 'array', readOnly: true },
    },
    actions: { search: { input: { type: 'object' }, output: { type: 'object' } } },
    events: { record: { data: { type: 'object' } } },
  },
  extensions: {
    properties: {
      extensions: { type: 'array', readOnly: true },
      registered: { type: 'array', readOnly: true },
    },
  },
}

/** The fake service, with P1.18's Things, as this phase's tests drive it. */
export class SystemThings {
  readonly server: FakeServer
  readonly client: Client
  /** The Things it serves. */
  readonly serving: ReadonlySet<SystemThing>
  system: SystemValues = { ...LAPTOP }
  status: Status = healthy()
  extensions = EXTENSIONS
  registered = REGISTERED
  /** The log's ring: its records, oldest first. */
  entries: Entry[] = []
  /** How many records the ring holds at most. */
  capacity = 10_000
  /** How many it let go. */
  dropped = 0
  /** The newest record's number, in this run. */
  lastSeq = 0
  files: LogFile[] = [
    {
      name: 'tetera-server.log',
      run: 'this',
      bytes: 24_576,
      modified: '2026-12-23T10:00:00Z',
      href: '/api/v1/logs/files/tetera-server.log',
    },
  ]
  /** Reads, by path under the API such as `system/properties`, or `search`, that fail. */
  readonly failing = new Map<string, string>()
  /** Each stream of the `logs` Thing's events opened, in order. */
  readonly logStreams: FakeEventStream[] = []
  /** Each stream of the `status` Thing's events opened, in order. */
  readonly statusStreams: FakeEventStream[] = []
  readonly #held = new Map<string, Promise<void>>()
  #invocations = 0
  #clock = Date.UTC(2026, 11, 23, 10, 0, 0)

  constructor(serving: Iterable<SystemThing> = ['system', 'status', 'logs', 'extensions']) {
    this.serving = new Set(serving)
    this.server = fakeServer({
      'GET /api/v1/things/': () =>
        json(Object.fromEntries([...this.serving].map((name) => [name, `${ROOT}${name}/`]))),
      'GET /api/v1/thing_descriptions/': () =>
        json(
          Object.fromEntries(
            [...this.serving].map((name) => [name, describeThing(name, DESCRIBED[name])]),
          ),
        ),
      // A held stream's answer comes later, as a proxy holds it until the first event.
      'GET /api/v1/logs/events': async (request) => {
        await this.#release('logs/events')
        return this.#stream(request, this.logStreams)
      },
      'GET /api/v1/status/events': async (request) => {
        await this.#release('status/events')
        return this.#stream(request, this.statusStreams)
      },
      'POST /api/v1/logs/search': (request) => this.#search(request),
    })
    const reads: Record<string, () => unknown> = {
      'system/properties': () => this.system,
      'status/status': () => this.status,
      'status/level': () => this.status.level,
      'logs/files': () => this.files,
      'logs/ring': () => ({
        capacity: this.capacity,
        held: this.entries.length,
        dropped: this.dropped,
        last_seq: this.lastSeq,
      }),
      'extensions/properties': () => ({
        extensions: this.extensions,
        registered: this.registered,
      }),
      'extensions/extensions': () => this.extensions,
      'extensions/registered': () => this.registered,
    }
    for (const key of Object.keys(LAPTOP) as (keyof SystemValues)[]) {
      reads[`system/${key}`] = () => this.system[key]
    }
    for (const [path, read] of Object.entries(reads)) {
      this.server.routes.set(`GET /api/v1/${path}`, async () => {
        // A held answer comes later, as the value, or the failure, is then.
        await this.#release(path)
        const failing = this.failing.get(path)
        if (failing !== undefined) return problem(500, 'Internal Server Error', failing)
        return json(read())
      })
    }
    this.client = new Client({ root: ROOT, fetch: this.server.fetch })
  }

  /**
   * Holds the answer to the next read of `path`, under the API such as `status/status`, to the
   * next `search`, or to the next stream of a Thing's events, `logs/events`, until the function
   * returned is called.
   */
  hold(path: string): () => void {
    let release = () => {}
    this.#held.set(path, new Promise<void>((resolve) => (release = resolve)))
    return () => release()
  }

  /** The inputs `search` was invoked with, in order. */
  searches(): Query[] {
    return this.server
      .requests('POST /api/v1/logs/search')
      .map((request) => JSON.parse(request.body ?? '{}') as Query)
  }

  /** How many times `path`, under the API, was read. */
  reads(path: string): number {
    return this.server.requests(`GET /api/v1/${path}`).length
  }

  /** Whether a stream of the `logs` Thing's events is open. */
  get followingLog(): boolean {
    return this.logStreams.some((stream) => stream.open)
  }

  /** Whether a stream of the `status` Thing's events is open. */
  get followingStatus(): boolean {
    return this.statusStreams.some((stream) => stream.open)
  }

  /**
   * Logs a record: kept in the ring, its oldest let go past its capacity, and sent as `record`
   * on each stream of the log's events, unless `quiet`, as teta-wot drops one in a burst.
   */
  log(
    level: Entry['level'],
    target: string,
    message: string,
    parts: RecordParts = {},
    quiet = false,
  ): Entry {
    this.#clock += 1_000
    this.lastSeq += 1
    const [invocation, thing, action] = parts.invocation ?? []
    const entry: Entry = {
      seq: this.lastSeq,
      time: parts.time ?? new Date(this.#clock).toISOString().replace('.000Z', 'Z'),
      level,
      target,
      message,
      ...(parts.fields === undefined ? {} : { fields: parts.fields }),
      ...(invocation === undefined ? {} : { invocation }),
      ...(thing === undefined ? {} : { thing }),
      ...(action === undefined ? {} : { action }),
    }
    this.entries.push(entry)
    if (this.entries.length > this.capacity) {
      this.entries.shift()
      this.dropped += 1
    }
    if (!quiet) this.send('logs', 'record', entry)
    return entry
  }

  /** Logs `count` records at `level` from `target`, numbered in their messages. */
  logMany(count: number, level: Entry['level'] = 'info', target = 'tetera_server'): Entry[] {
    return Array.from({ length: count }, (_, i) => this.log(level, target, `record ${i + 1}`))
  }

  /** Sends `data` as Thing `thing`'s event `event`, on each of its streams open. */
  send(thing: 'logs' | 'status', event: string, data: unknown): void {
    const streams = thing === 'logs' ? this.logStreams : this.statusStreams
    for (const stream of streams) if (stream.open) stream.send(data, event)
  }

  /** The status changes to `status`, said as `changed`. */
  change(status: Status): void {
    this.status = status
    this.send('status', 'changed', status)
  }

  /** A new run of the server: its log begun again from its first record, its start later. */
  newRun(started = '2026-12-23T11:00:00Z'): void {
    this.entries = []
    this.dropped = 0
    this.lastSeq = 0
    this.system = { ...this.system, started }
  }

  /** Waits for the answer to `path` held, if it is. */
  async #release(path: string): Promise<void> {
    const held = this.#held.get(path)
    this.#held.delete(path)
    await held
  }

  #stream(request: Received, kept: FakeEventStream[]): Response {
    const stream = this.server.eventStream(request)
    kept.push(stream)
    return stream.response
  }

  async #search(request: Received): Promise<Response> {
    const input = JSON.parse(request.body ?? '{}') as Query
    const failing = this.failing.get('search')
    if (failing !== undefined) return problem(500, 'Internal Server Error', failing)
    // The page is the ring as it was when asked; a held answer comes later.
    const output = search(this.entries, input, this.lastSeq)
    await this.#release('search')
    this.#invocations += 1
    const id = `00000000-0000-4000-8000-${String(this.#invocations).padStart(12, '0')}`
    const record = invocationRecord(id, 'completed', {
      thing: 'logs',
      actionName: 'search',
      input,
      output,
    })
    return json(record, 201)
  }
}

/** A component mounted with the fake service's client. */
export interface Mounted {
  readonly root: HTMLElement
  /** Its props, which a test may change. */
  readonly props: Record<string, unknown>
  /** The first element matching `selector`, in the document; throws if none. */
  find<E extends Element = HTMLElement>(selector: string): E
  /** The elements matching `selector`, in the document. */
  all<E extends Element = HTMLElement>(selector: string): E[]
  /** Takes it out of the page, and stops the connection. */
  unmount(): void
}

/**
 * `component` with `props`, mounted in an app with Pinia, `service`'s client and the shell's
 * shortcuts provided.
 */
export function mountWith(
  service: SystemThings,
  component: Component,
  props: Record<string, unknown> = {},
): Mounted {
  const root = document.createElement('div')
  document.body.append(root)
  const state = reactive({ ...props })
  const Host = defineComponent(() => {
    provideShortcuts()
    return () => h(component, { ...state })
  })
  const app = createApp(Host)
  const pinia = createPinia()
  app.use(pinia)
  provideClient(app, service.client)
  setActivePinia(pinia)
  app.mount(root)
  const all = <E extends Element = HTMLElement>(selector: string): E[] => [
    ...document.body.querySelectorAll<E>(selector),
  ]
  return {
    root,
    props: state,
    find<E extends Element = HTMLElement>(selector: string): E {
      const found = all<E>(selector)[0]
      if (found === undefined) throw new Error(`nothing matches \`${selector}\``)
      return found
    },
    all,
    unmount() {
      app.runWithContext(() => useConnectionStore().connection.stop())
      app.unmount()
      root.remove()
    },
  }
}
