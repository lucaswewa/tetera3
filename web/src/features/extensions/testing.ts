// Settings › Extensions in a unit test (P2.17): the fake service of P1.12's panels' tests
// (src/server-ui/testing.ts), with the Things the section reads, as the server serves them. The
// `extensions` Thing (P2.14) keeps its packages as a start does: what this start did with each,
// and what the next will, from which `installed`, `plan`, `pending` and `restart_needed` are
// read. Its actions end at once, as the server's do, and its upload, a route beside it, takes the
// bytes the client sends as a call's body. The preview (P2.24) has its live node, which a reset
// clears, the nodes it offers, and the error it tells. Power (P2.16) has its actions, and its
// request and confirmation. The tab is mounted at `#/settings/extensions`, on P1.11's router
// with the other tabs stubs, with Pinia and the fake service's client, as the app has it.
import { createPinia, setActivePinia, type Pinia } from 'pinia'
import { createApp, defineComponent, h, type Component } from 'vue'
import { createMemoryHistory, type Router } from 'vue-router'
import { provideClient, useConnectionStore } from '../../api'
import { invocationRecord, json, problem, type Received } from '../../api/testing'
import { createAppRouter, type Views } from '../../app/router'
import { TABS, type TabId } from '../../app/tabs'
import { Service, type ServedThing } from '../../server-ui/testing'
import { until } from '../../ui/testing'
import { SettingsPage } from '../settings'
import type { Does, Installed, Manifest, Pending, Planned, RestartReason } from './extensions'
import type { LiveNode, Offered } from './live-node'
import type { PowerActions } from './restart'

/** Where packages are uploaded, as P2.14 serves it. */
export const PACKAGES = '/api/v1/extensions/packages'

/** The most bytes a package may hold, as P2.14's limit: 2 GiB. */
export const LIMIT = 2 * 1024 ** 3

/** A start's version of a package, and what it does with it. */
export interface FakeStart {
  readonly version: string
  readonly does: Does
  readonly guard?: string | null
  readonly why?: string | null
}

/** A package, as the fake service keeps it. */
export interface FakePackage {
  readonly id: string
  /** Its state, null when it can't be read. */
  state: { version: string; sha256: string; enabled: boolean; remove: boolean } | null
  /** Its manifest, null when it isn't read. */
  manifest: Manifest | null
  /** What this start did with it: none if it was installed since. */
  now: FakeStart | undefined
  /** What the next start will do with it, if not what its state says. */
  refusedNext?: FakeStart
}

/** A manifest of the extension `id`, `name`, as the numbers fixture's, changed by `parts`. */
export function manifest(
  id: string,
  name: string,
  parts: Partial<Manifest['extension']> & {
    rust?: Manifest['rust']
    python?: Manifest['python']
  } = {},
): Manifest {
  const { rust, python, ...extension } = parts
  return {
    extension: {
      id,
      name,
      publisher: 'Example',
      version: '0.1.0',
      license: 'MIT OR Apache-2.0',
      description: 'Nodes on numbers and tables, run across ABI 1.',
      extension_api: '^1.0.0-alpha.2',
      provides: {
        devices: [],
        nodes: ['numbers.add', 'numbers.sum'],
        workflows: [],
        panels: [],
        card_types: [],
      },
      permissions: [],
      ...extension,
    },
    rust: rust === undefined ? { library: 'lib/ext_fixture_numbers.dll' } : rust,
    python: python ?? null,
  }
}

/** A package of `id` at `version`, enabled, as this start loaded it unless `now` says. */
export function loaded(
  id: string,
  name: string,
  version = '0.1.0',
  now: FakeStart | undefined = { version, does: 'load' },
): FakePackage {
  return {
    id,
    state: { version, sha256: `${id}-${version}-sha`, enabled: true, remove: false },
    manifest: manifest(id, name, { version }),
    now,
  }
}

/** `id`, installed since this start, which didn't see it: the next start loads it. */
export function since(id: string, name: string, version = '0.1.0'): FakePackage {
  return { ...loaded(id, name, version), now: undefined }
}

/** The nodes the preview offers, as the built-in server's `live_nodes` lists them, in part. */
export const NODES: readonly Offered[] = [
  {
    node: 'tetera.crop',
    version: '1.0.0',
    summary: 'The part of an image inside a rectangle.',
    by: 'tetera.pipeline',
    parameters: {
      type: 'object',
      additionalProperties: false,
      properties: {
        x: { type: 'integer', format: 'uint32', minimum: 0, description: 'Its first column.' },
        y: { type: 'integer', format: 'uint32', minimum: 0, description: 'Its first row.' },
        width: { type: 'integer', format: 'uint32', minimum: 0, description: 'Its width.' },
        height: { type: 'integer', format: 'uint32', minimum: 0, description: 'Its height.' },
      },
      required: ['x', 'y', 'width', 'height'],
      title: 'CropParameters',
    },
  },
  {
    node: 'tetera.display',
    version: '1.0.0',
    summary: 'An image’s levels and a tone curve, to 8 bits.',
    by: 'tetera.nodes-stock',
    parameters: {
      type: 'object',
      properties: {
        levels: { type: 'array', items: { $ref: '#/$defs/LevelsParameter' }, minItems: 1 },
      },
      required: ['levels'],
    },
  },
]

/** Power's actions, as a server run in a console says them, with its dry run. */
export function powerActions(restart: 'unavailable' | 'available' = 'unavailable'): PowerActions {
  return {
    dry_run: true,
    confirm_within_s: 30,
    actions: [
      {
        action: 'restart_service',
        what: 'Restarts Tetera’s service: unfinished work is cancelled, and it is back in seconds',
        commands: ['powershell.exe -NoProfile -Command Restart-Service -Name Tetera'],
        unavailable:
          restart === 'unavailable'
            ? 'the server runs in a console, not as the service `Tetera`, which isn’t installed: restart it where it runs'
            : null,
      },
      {
        action: 'reboot',
        what: 'Restarts the PC',
        commands: ['shutdown.exe /r /t 30'],
        unavailable: null,
      },
    ],
  }
}

/** Which Things the fake service serves. */
export interface ExtensionsParts {
  readonly extensions?: boolean
  readonly preview?: boolean
  readonly power?: boolean
  /** Whether the server takes packages: it does unless told. */
  readonly upload?: boolean
}

/** The Things served, as `parts` asks. */
function things(parts: ExtensionsParts): Record<string, ServedThing> {
  const served: Record<string, ServedThing> = {}
  const id = { type: 'object' as const, properties: { id: { type: 'string' as const } } }
  if (parts.extensions !== false) {
    served.extensions = {
      properties: Object.fromEntries(
        [
          'installed',
          'plan',
          'pending',
          'restart_needed',
          'upload',
          'extensions',
          'registered',
        ].map((name) => [name, { type: 'array' as const, readOnly: true }]),
      ),
      actions: { enable: { input: id }, disable: { input: id }, remove: { input: id } },
      values: {
        upload: parts.upload === false ? null : { href: PACKAGES, limit: LIMIT },
        extensions: [],
        registered: [],
      },
    }
  }
  if (parts.preview !== false) {
    served.preview = {
      properties: {
        live_node: { type: 'object' },
        live_nodes: { type: 'array', readOnly: true },
        live_node_error: { type: 'object', readOnly: true, observable: true },
      },
      values: { live_node: null, live_nodes: NODES, live_node_error: null },
    }
  }
  if (parts.power !== false) {
    const action = { type: 'object' as const }
    served.power = {
      properties: { actions: { type: 'object', readOnly: true } },
      actions: { request: { input: action }, confirm: { input: action } },
      values: { actions: powerActions() },
    }
  }
  return served
}

/** What the next start does with `one`, as its state says, unless it is refused. */
function nextOf(one: FakePackage): FakeStart {
  if (one.state === null) return { version: '', does: 'failed', why: 'its state can’t be read' }
  const version = one.state.version
  if (one.state.remove) return { version, does: 'removed' }
  if (!one.state.enabled) return { version, does: 'disabled' }
  return one.refusedNext ?? { version, does: 'load' }
}

/** A start as the server answers it: its guard and why, null when it says none. */
const startOf = (start: FakeStart) => ({
  version: start.version,
  does: start.does,
  guard: start.guard ?? null,
  why: start.why ?? null,
})

/** The words a start's reason gives, as P2.14 says them, in part. */
function reasonOf(id: string, next: FakeStart | undefined): string {
  if (next === undefined) return `${id} is gone at the next start.`
  if (next.does === 'load') return `${id} ${next.version} is installed: it loads at the next start.`
  if (next.does === 'removed') return `${id} ${next.version} is removed at the next start.`
  return `${id} ${next.version} is ${next.does} at the next start.`
}

/** The fake service, as the section's tests drive it. */
export class ExtensionsService extends Service {
  /** The packages, as the next start will find them. */
  packages: FakePackage[] = []
  /** Each package uploaded, as the client sent it. */
  readonly uploads: Received[] = []
  /** What the next upload answers, and does: install `package`, unless told otherwise. */
  uploadAnswer: (request: Received) => Response | Promise<Response> = () =>
    problem(422, 'Invalid argument', 'the package is refused by its zip guard: no ZIP')
  /** The refusals of the packages' actions, by action: the problem's words. */
  readonly refusing = new Map<string, string>()
  /** What a confirmation of power's answers. */
  confirmAnswer: (token: string) => Response = (token) =>
    this.#ended('power', 'confirm', 'completed', {
      action: 'restart_service',
      dry_run: true,
      commands: [`restart, confirmed with ${token}`],
      output: [],
    })
  /** Why power refuses a request, if it does: as busy, while a hardware job runs. */
  powerRefusal: string | undefined
  #runs = 0

  constructor(parts: ExtensionsParts = {}) {
    super(things(parts))
    const routes = this.server.routes
    if (parts.extensions !== false) {
      for (const action of ['enable', 'disable', 'remove'] as const) {
        routes.set(`POST /api/v1/extensions/${action}`, (request: Received) =>
          this.#change(action, JSON.parse(request.body ?? '{}') as { id: string }),
        )
      }
      if (parts.upload !== false) {
        routes.set(`POST ${PACKAGES}`, (request: Received) => {
          this.uploads.push(request)
          return this.uploadAnswer(request)
        })
      }
      this.sync()
    }
    if (parts.preview !== false) {
      routes.set('POST /api/v1/preview/live_node/reset', () => {
        this.values.preview!.live_node = null
        return json(null)
      })
    }
    if (parts.power !== false) {
      routes.set('POST /api/v1/power/request', (request: Received) => {
        const input = JSON.parse(request.body ?? '{}') as { action: string }
        if (this.powerRefusal !== undefined) {
          return this.#failed('power', 'request', this.powerRefusal)
        }
        return this.#ended('power', 'request', 'completed', {
          token: 'a1b2c3d4e5f60718293a4b5c6d7e8f90',
          action: input.action,
          dry_run: true,
          commands: ['restart'],
          expires: '2026-12-26T10:00:30Z',
        })
      })
      routes.set('POST /api/v1/power/confirm', (request: Received) => {
        const { token } = JSON.parse(request.body ?? '{}') as { token: string }
        return this.confirmAnswer(token)
      })
    }
  }

  /** An invocation of `thing`'s `action`, ended as `status` with `output`, as a 201. */
  #ended(thing: string, action: string, status: 'completed', output: unknown): Response {
    const id = `ended-${++this.#runs}`
    const record = invocationRecord(id, status, { thing, actionName: action, output })
    this.server.routes.set(`GET /api/v1/action_invocations/${id}`, () => json(record))
    return json(record, 201)
  }

  /** An invocation of `thing`'s `action`, ended in an error, `detail`, as a 201. */
  #failed(thing: string, action: string, detail: string): Response {
    const id = `ended-${++this.#runs}`
    const record = invocationRecord(id, 'error', {
      thing,
      actionName: action,
      error: { title: 'Error', status: 409, detail, type: null, instance: null },
    })
    this.server.routes.set(`GET /api/v1/action_invocations/${id}`, () => json(record))
    return json(record, 201)
  }

  /** A package's change, as the server makes it: its state, or a refusal. */
  #change(action: 'enable' | 'disable' | 'remove', { id }: { id: string }): Response {
    const refused = this.refusing.get(action)
    const one = this.packages.find((each) => each.id === id)
    if (refused !== undefined || one === undefined || one.state === null) {
      return this.#failed('extensions', action, refused ?? `not_found: no package ${id}`)
    }
    if (action === 'enable') one.state = { ...one.state, enabled: true, remove: false }
    if (action === 'disable') one.state = { ...one.state, enabled: false }
    if (action === 'remove') {
      one.state = { ...one.state, remove: true }
      // A start reads no manifest of one whose removal is asked.
      one.manifest = null
    }
    this.sync()
    return this.#ended('extensions', action, 'completed', one.state)
  }

  /** The Thing's properties, from the packages as they are now. */
  sync(): void {
    const values = this.values.extensions
    if (values === undefined) return
    const installed: Installed[] = this.packages.map((one) => ({
      id: one.id,
      state: one.state,
      manifest: one.manifest,
      next: startOf(nextOf(one)),
    }))
    const plan: Planned[] = this.packages
      .filter((one) => one.now !== undefined)
      .map((one) => ({ id: one.id, ...startOf(one.now!) }))
    const pending: Pending[] = this.packages
      .filter((one) => {
        const next = nextOf(one)
        return one.now?.version !== next.version || one.now?.does !== next.does
      })
      .map((one) => ({
        id: one.id,
        now: one.now === undefined ? null : startOf(one.now),
        next: startOf(nextOf(one)),
      }))
    const restart: RestartReason[] = pending.map((one) => ({
      extension: one.id,
      why: reasonOf(one.id, nextOf(this.packages.find((p) => p.id === one.id)!)),
    }))
    values.installed = installed
    values.plan = plan
    values.pending = pending
    values.restart_needed = restart
  }

  /** The next upload installs `one`, answering as the server does. */
  installs(one: FakePackage, changed = true): void {
    this.uploadAnswer = () => {
      this.packages = [...this.packages.filter((each) => each.id !== one.id), one]
      this.sync()
      const state = one.state!
      return json({ id: one.id, version: state.version, sha256: state.sha256, changed })
    }
  }

  /** Each upload is refused by `guard`, as the server's problem says it. */
  refusesUploads(guard: string, why: string): void {
    this.uploadAnswer = () =>
      new Response(
        JSON.stringify({
          type: 'https://tetera.dev/problems#invalid_argument',
          title: 'Invalid argument',
          status: 422,
          detail: `the package is refused by its ${guard} guard: ${why}`,
          instance: null,
          guard,
        }),
        { status: 422, headers: { 'Content-Type': 'application/problem+json' } },
      )
  }

  /** A start: removals carried out, and what each package does now as its state says. */
  start(): void {
    this.packages = this.packages
      .filter((one) => one.state?.remove !== true)
      .map((one) => ({ ...one, now: nextOf(one) }))
    this.sync()
  }

  /** The live view's node, as `live_node` holds it now. */
  get liveNode(): LiveNode | null {
    return (this.values.preview?.live_node ?? null) as LiveNode | null
  }
}

/** Each other tab's stub view: a component with state, as the router looks at what it unmounts. */
const STUBS = Object.fromEntries(
  TABS.map((tab): [TabId, Component] => [tab.id, defineComponent(() => () => h('h1', tab.label))]),
) as Views

/** The tab mounted at a route. */
export interface MountedSection {
  readonly root: HTMLElement
  readonly router: Router
  readonly pinia: Pinia
  /** The first element matching `selector`, in the document; throws if none. */
  find<E extends Element = HTMLElement>(selector: string): E
  /** The elements matching `selector`, in the document. */
  all<E extends Element = HTMLElement>(selector: string): E[]
  /** Takes it out of the page, and stops the connection. */
  unmount(): void
}

/**
 * The Settings tab at `path`, Extensions unless told, in an app with Pinia, `service`'s client
 * and P1.11's router, as P1.28's `mountSettings` mounts it for its own fake service.
 */
export async function mountSection(
  service: Service,
  path = '/settings/extensions',
): Promise<MountedSection> {
  const router = createAppRouter(createMemoryHistory(), { ...STUBS, settings: SettingsPage })
  await router.push(path)
  const root = document.createElement('div')
  document.body.append(root)
  const Host = defineComponent(() => () => h('main', h(SettingsPage)))
  const app = createApp(Host)
  const pinia = createPinia()
  app.use(pinia)
  app.use(router)
  provideClient(app, service.client)
  setActivePinia(pinia)
  app.mount(root)
  await router.isReady()
  const all = <E extends Element = HTMLElement>(selector: string): E[] => [
    ...document.body.querySelectorAll<E>(selector),
  ]
  return {
    root,
    router,
    pinia,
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

/** The row of the package `id`. */
export function row(m: MountedSection, id: string): HTMLElement {
  return m.find(`[data-extension="${id}"]`)
}

/** What row `id` says of `fact`: what it provides, or a start, by its attribute. */
export function fact(m: MountedSection, id: string, attribute: string): string {
  return row(m, id).querySelector(`[${attribute}] dd`)?.textContent?.trim() ?? ''
}

/** The IDs listed, in order. */
export function listed(m: MountedSection): string[] {
  return m.all('[data-extension]').map((one) => one.dataset.extension ?? '')
}

/** `files` chosen with the package's chooser, once it is there, as a person chooses them. */
export async function choose(m: MountedSection, ...files: File[]): Promise<void> {
  const input = await until(() => m.find<HTMLInputElement>('input[data-package]'))
  Object.defineProperty(input, 'files', { value: files, configurable: true })
  input.dispatchEvent(new Event('change', { bubbles: true }))
}

/** A package's file, `name`, of `size` bytes. */
export function tetx(name = 'numbers-0.1.0.tetx', size = 2_048): File {
  return new File([new Uint8Array(size)], name)
}
