// The Settings tab in a unit test (P1.28): the fake service of P1.12's panels' tests
// (src/server-ui/testing.ts), with the Things its sections draw, as P1.17, P1.18 and P1.25 serve
// them: the stage, its frame's inversions and its own panel; the camera, its panel and its
// `configured` event; the simulation, its panel, its devices and its upload, linked as
// `edit-media`, whose bytes the page's own `fetch` sends; the system's data root and port; and the
// status, whose lock a test holds. The tab is mounted at a route of P1.11's router, the other tabs
// stubs, with Pinia and the fake service's client, as the app has it.
import { createPinia, setActivePinia, type Pinia } from 'pinia'
import { vi } from 'vitest'
import { createApp, defineComponent, h, type Component } from 'vue'
import { createMemoryHistory, type Router } from 'vue-router'
import { provideClient, useConnectionStore } from '../../api'
import {
  describeThing,
  json,
  problem,
  type FakeEventStream,
  type Received,
} from '../../api/testing'
import { createAppRouter, type Views } from '../../app/router'
import { TABS, type TabId } from '../../app/tabs'
import { Service, type ServedThing } from '../../server-ui/testing'
import type { Status } from '../status'
import SettingsPage from './SettingsPage.vue'

/** The camera's panel, as the simulated camera serves it: its settings, then its provider's. */
export const CAMERA_PANEL = {
  elements: [
    {
      kind: 'group',
      title: 'Camera',
      elements: [
        {
          kind: 'number',
          property: 'exposure',
          label: 'Exposure',
          help: 'How long each frame is exposed.',
          unit: 'ms',
          min: 0.01,
          max: 10_000,
        },
        { kind: 'number', property: 'gain', label: 'Gain', min: 1, max: 16 },
      ],
    },
    {
      kind: 'help',
      text: [
        { text: 'Simulated camera (`sim-camera`): its settings are read when the server starts.' },
      ],
    },
    {
      kind: 'group',
      title: 'Sensor',
      elements: [{ kind: 'integer', property: 'width', label: 'Width', unit: 'px', min: 64 }],
    },
  ],
}

/** The stage's own panel, as the simulated stage serves it, in part. */
export const STAGE_PANEL = {
  elements: [
    {
      kind: 'group',
      title: 'X',
      elements: [{ kind: 'number', property: 'x_min_um', label: 'Travel from', unit: 'µm' }],
    },
  ],
}

/** The simulation's panel, in part: its help, the slide's kind, and a fault with Clear. */
export function simulationPanel(picture = 'No picture has been uploaded yet.') {
  return {
    elements: [
      { kind: 'help', text: [{ text: 'The simulated instrument.' }] },
      {
        kind: 'group',
        title: 'Sample',
        elements: [
          {
            kind: 'select',
            property: 'sample_type',
            label: 'Sample',
            options: [
              { label: 'Blobs', value: 'blobs' },
              { label: 'Picture', value: 'image' },
            ],
          },
          { kind: 'help', text: [{ text: picture }] },
        ],
      },
      {
        kind: 'group',
        title: 'Faults',
        elements: [
          {
            kind: 'button',
            action: 'inject',
            label: 'Disconnect it',
            input: { fault: 'camera_disconnect' },
          },
          { kind: 'button', action: 'clear', label: 'Clear the faults' },
        ],
      },
    ],
  }
}

/** The status as P1.18 says it: healthy, the lock free unless held for `title`. */
export function statusOf(holder?: string, waiting = 0): Status {
  const claim = (title: string) => ({
    work: { type: 'action' as const, id: '6d1f3c8e-27a3-4a43-9c35-1b2f6f0e9a10' },
    kind: 'stage.move_absolute',
    title,
    owner: 'app',
  })
  return {
    level: 'healthy',
    devices: [],
    jobs: [],
    lock: {
      holder:
        holder === undefined
          ? null
          : {
              claim: claim(holder),
              since: { mono: 1, utc: '2026-12-23T10:00:00Z' },
              depth: 1,
            },
      waiting: Array.from({ length: waiting }, () => claim('A capture')),
    },
    at: '2026-12-23T10:00:00Z',
  }
}

/** Which Things the fake service serves, and how. */
export interface SettingsParts {
  readonly stage?: boolean
  readonly camera?: boolean
  /** The simulation, and which devices it simulates: both unless told. */
  readonly simulation?: boolean | { readonly stage: boolean; readonly camera: boolean }
  readonly system?: boolean
  readonly status?: boolean
  /** Whether the simulation's description links its upload: it does unless told. */
  readonly upload?: boolean
}

/** The Things served, as `parts` asks. */
function things(parts: SettingsParts): Record<string, ServedThing> {
  const served: Record<string, ServedThing> = {}
  if (parts.stage !== false) {
    served.stage = {
      properties: {
        axis_inverted: { type: 'object' },
        settings_ui: { type: 'object', readOnly: true },
        x_min_um: { type: 'number' },
      },
      values: {
        axis_inverted: { x: false, y: false, z: false },
        settings_ui: STAGE_PANEL,
        x_min_um: -50_000,
      },
    }
  }
  if (parts.camera !== false) {
    served.camera = {
      properties: {
        manual_camera_settings: { type: 'object', readOnly: true },
        exposure: { type: 'number' },
        gain: { type: 'number' },
        width: { type: 'integer' },
      },
      events: { configured: {} },
      values: { manual_camera_settings: CAMERA_PANEL, exposure: 10, gain: 1, width: 640 },
    }
  }
  if (parts.simulation !== false) {
    const simulated =
      typeof parts.simulation === 'object' ? parts.simulation : { stage: true, camera: true }
    served.simulation = {
      properties: {
        settings_ui: { type: 'object', readOnly: true },
        simulated: { type: 'object', readOnly: true },
        sample_type: { type: 'string' },
        sample_image: { type: 'object', readOnly: true },
      },
      actions: { inject: { input: { type: 'object' } }, clear: {} },
      values: {
        settings_ui: simulationPanel(),
        simulated,
        sample_type: 'blobs',
        sample_image: null,
      },
    }
  }
  if (parts.system !== false) {
    served.system = {
      properties: {
        data_root: { type: 'string', readOnly: true },
        port: { type: 'integer', readOnly: true },
      },
      values: { data_root: 'C:\\ProgramData\\Tetera', port: 5000 },
    }
  }
  if (parts.status !== false) {
    served.status = {
      properties: { status: { type: 'object', readOnly: true } },
      values: { status: statusOf() },
    }
  }
  return served
}

/** Where the simulation's pictures are uploaded, as P1.25 links it. */
export const UPLOAD = '/api/v1/simulation/sample_image'

/** A picture uploaded, as the page's `fetch` sent it. */
export interface Upload {
  readonly url: URL
  readonly method: string
  readonly type: string | null
  readonly body: unknown
}

/** The fake service, as the Settings tab's tests drive it. */
export class SettingsService extends Service {
  /** Each picture the page uploaded, in order. */
  readonly uploads: Upload[] = []
  /** What the upload answers: what the slide shows of the picture, or a problem. */
  uploadAnswer: () => Response = () => {
    const name = this.uploads.at(-1)?.url.searchParams.get('name') ?? null
    return json({ name, width: 64, height: 48, uploaded: true })
  }
  /** Each Thing's streams of events, by Thing. */
  readonly #events = new Map<string, FakeEventStream[]>()

  constructor(parts: SettingsParts = {}) {
    const served = things(parts)
    super(served)
    const descriptions = Object.fromEntries(
      Object.entries(served).map(([name, thing]) => [name, describeThing(name, thing)]),
    )
    const simulation = descriptions.simulation
    if (simulation !== undefined && parts.upload !== false) {
      descriptions.simulation = {
        ...simulation,
        links: [
          ...(simulation.links ?? []),
          { href: UPLOAD, type: 'application/json', rel: 'edit-media' },
        ],
      }
      this.server.routes.set(`PUT ${UPLOAD}`, () => {
        const answer = this.uploadAnswer()
        if (answer.ok) {
          const name = this.uploads.at(-1)?.url.searchParams.get('name') ?? null
          this.values.simulation!.sample_type = 'image'
          this.values.simulation!.settings_ui = simulationPanel(`${name}: 64 × 48 pixels.`)
        }
        return answer
      })
    }
    this.server.routes.set('GET /api/v1/thing_descriptions/', () => json(descriptions))
    for (const [name, thing] of Object.entries(served)) {
      if (Object.keys(thing.events ?? {}).length === 0) continue
      this.server.routes.set(`GET /api/v1/${name}/events`, (request: Received) => {
        const stream = this.server.eventStream(request)
        this.#events.set(name, [...(this.#events.get(name) ?? []), stream])
        return stream.response
      })
    }
    // The page's own fetch, which uploads a picture's bytes: kept, then asked of the service.
    vi.stubGlobal('fetch', (input: RequestInfo | URL, init: RequestInit = {}) => {
      const url = new URL(String(input instanceof Request ? input.url : input))
      const headers = new Headers(init.headers)
      this.uploads.push({
        url,
        method: init.method ?? 'GET',
        type: headers.get('Content-Type'),
        body: init.body,
      })
      return this.server.fetch(input, init)
    })
  }

  /** Refuses each upload with a problem, as the service refuses a file that isn't a picture. */
  refuseUploads(detail: string): void {
    this.uploadAnswer = () =>
      problem(422, 'Unprocessable Entity', detail, 'https://tetera.dev/problems#invalid_argument')
  }

  /** Tells `event` of `thing`, with `data`, on its open streams of events. */
  event(thing: string, event: string, data: unknown = {}): void {
    for (const stream of this.#events.get(thing) ?? []) {
      if (stream.open) stream.send(data, event)
    }
  }

  /** Whether a stream of `thing`'s events is open. */
  hears(thing: string): boolean {
    return (this.#events.get(thing) ?? []).some((stream) => stream.open)
  }
}

/** Each other tab's stub view: a component with state, as the router looks at what it unmounts. */
const STUBS = Object.fromEntries(
  TABS.map((tab): [TabId, Component] => [tab.id, defineComponent(() => () => h('h1', tab.label))]),
) as Views

/** The tab mounted at a route. */
export interface MountedSettings {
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

/** The Settings tab at `path`, in an app with Pinia, `service`'s client and P1.11's router. */
export async function mountSettings(
  service: SettingsService,
  path = '/settings',
): Promise<MountedSettings> {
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

/** The link to the section titled `title`, in the tab's pane. */
export function link(m: MountedSettings, title: string): HTMLAnchorElement {
  const found = m.all<HTMLAnchorElement>('.pane a').find((a) => a.textContent?.trim() === title)
  if (found === undefined) throw new Error(`no link to ${title}`)
  return found
}

/** The control a label names, `label` its text, within `within`. */
export function control<E extends HTMLElement = HTMLInputElement>(
  within: ParentNode,
  label: string,
): E {
  const named = [...within.querySelectorAll('label')].find((l) => l.textContent?.trim() === label)
  const found = named === undefined ? null : document.getElementById(named.htmlFor)
  if (found === null) throw new Error(`no control labelled ${label}`)
  return found as E
}

/** The button named `label`, by its text or its `aria-label`, in `within`. */
export function button(label: string, within: ParentNode = document.body): HTMLButtonElement {
  const found = [...within.querySelectorAll<HTMLButtonElement>('button')].find(
    (b) => b.textContent?.trim() === label || b.getAttribute('aria-label') === label,
  )
  if (found === undefined) throw new Error(`no button ${label}`)
  return found
}

/** The section's heading and the line under it. */
export function heading(m: MountedSettings): string {
  return m.find('#settings-section-title').textContent?.trim() ?? ''
}
