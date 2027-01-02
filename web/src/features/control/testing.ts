// The Control tab in a unit test (P1.26): the fake service of P1.12's panels' tests
// (src/server-ui/testing.ts), with the instrument's Things as P1.17, P1.24 and P1.19 serve them,
// in the parts the tab uses: the stage, whose jogs end as they are asked unless a test holds
// them, and which homes unless told; the camera, its configuration, capabilities and panel, as
// the simulated camera serves them; the light, if asked for; the objective in place, if asked
// for; the preview's stream, if asked for; the capture and autofocus workflows, whose runs a test
// ends; the Gallery's details, and the settings store's records (P3.10), answered at once; and
// the instrument's status, its lock free unless a test takes it. Each Thing's stream of events,
// which a test writes to; and the tab mounted as the app has it, with Pinia, the fake service's
// client and the shell's shortcuts.
import { createPinia, setActivePinia } from 'pinia'
import { createApp, defineComponent, h, type Component } from 'vue'
import { provideClient, useConnectionStore, type ValueOf } from '../../api'
import {
  invocationRecord,
  jpeg,
  json,
  type FakeEventStream,
  type FakeMjpegStream,
  type Received,
} from '../../api/testing'
import { provideShortcuts, type ShortcutRegistry } from '../../app/shortcuts'
import { Service, type Run, type ServedThing } from '../../server-ui/testing'
import type { CaptureJob, Details } from './capture'
import type { Position, StageState } from './position'

/** The camera's panel of its exposure, gain and mode, as the simulated camera serves it. */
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
          step: 0.01,
        },
        {
          kind: 'number',
          property: 'gain',
          label: 'Gain',
          help: 'The gain, as a factor: 1 is none.',
          min: 1,
          max: 16,
          step: 0.01,
        },
        {
          kind: 'select',
          property: 'mode',
          label: 'Mode',
          help: 'How the sensor is read out.',
          options: [
            { label: 'full', value: 0 },
            { label: 'binned 2 × 2', value: 1 },
          ],
        },
      ],
    },
    { kind: 'help', text: [{ text: 'Simulated camera (`sim-camera`).' }] },
    {
      kind: 'group',
      title: 'Sensor',
      elements: [
        { kind: 'integer', property: 'width', label: 'Width', unit: 'px', min: 64, max: 4096 },
      ],
    },
  ],
}

/** The simulated camera's capabilities, as far as the tab reads them: its modes' sizes. */
export const CAMERA_CAPABILITIES = {
  model: 'Tetera simulated camera',
  serial: null,
  modes: [
    { id: 0, name: 'full', width: 1600, height: 1200, field: { kind: 'full' }, formats: [] },
    {
      id: 1,
      name: 'binned 2 × 2',
      width: 800,
      height: 600,
      field: { kind: 'binned', binning: { x: 2, y: 2 } },
      formats: [],
    },
  ],
}

/** The simulated camera's configuration as it starts, as its `config` gives it (P1.17). */
export const CAMERA_CONFIG = {
  mode: 0,
  format: { kind: 'bayer16', pattern: 'RGGB', significant_bits: 12 },
  binning: { x: 1, y: 1 },
  binning_mode: 'sum',
  roi: null,
  exposure: 10,
  exposure_auto: 'off',
  gain: 1,
  white_balance: null,
  white_balance_auto: 'off',
  frame_rate: null,
  trigger: 'free_run',
} as const satisfies ValueOf<'camera', 'config'>

/** The instrument's status: healthy, its lock held for a job called `holder`, or free. */
export function statusHeldBy(holder?: string): unknown {
  const at = '2026-12-29T10:00:00Z'
  const work = { type: 'job', id: '01940000-0000-7000-8000-000000000009' }
  return {
    level: 'healthy',
    at,
    devices: [],
    jobs:
      holder === undefined
        ? []
        : [
            {
              id: work.id,
              kind: 'z_stack',
              title: holder,
              owner: 'app',
              state: 'running',
              submitted: at,
              started: at,
            },
          ],
    lock:
      holder === undefined
        ? { holder: null, waiting: [] }
        : {
            holder: {
              claim: { work, kind: 'z_stack', title: holder, owner: 'app' },
              since: { mono: 1, utc: at },
              depth: 1,
            },
            waiting: [],
          },
  }
}

/**
 * The instrument's status while a move holds its lock for a moment, as the stage's
 * `move_absolute` claims it, outside any job: no job runs.
 */
export function statusMoving(): unknown {
  const at = '2026-12-29T10:00:00Z'
  return {
    level: 'healthy',
    at,
    devices: [],
    jobs: [],
    lock: {
      holder: {
        claim: {
          work: { type: 'action', id: '5f0c1a9e-1d2b-4c3d-8e4f-000000000001' },
          kind: 'stage.move_absolute',
          title: 'Moving the stage',
          owner: 'app',
        },
        since: { mono: 1, utc: at },
        depth: 1,
      },
      waiting: [],
    },
  }
}

/** The light's capabilities: one channel, which dims unless told. */
export function lightCapabilities(dimmable = true): unknown {
  return { model: 'A light', channels: [{ name: 'transmitted', dimmable }] }
}

/** The stage's capabilities: homing to its origin, or, if it doesn't home, no home. */
export function stageCapabilities(homes = true): unknown {
  return { model: 'A stage', home: homes ? { x: 0, y: 0, z: 0 } : null }
}

/** What the fake instrument has. */
export interface ControlParts {
  /** The stage: there unless told. */
  readonly stage?: boolean
  /** Whether the stage homes, as its capabilities say: unless told. */
  readonly homes?: boolean
  /** The camera, with its panel: there unless told. */
  readonly camera?: boolean
  /** The light, dimming or not: none unless told. */
  readonly light?: { readonly dimmable: boolean } | false
  /** The capture workflow and the Gallery: there unless told. */
  readonly capture?: boolean
  /** The autofocus workflow: there unless told. */
  readonly autofocus?: boolean
  /** The objective in place, by its name, served by a turret: no turret unless told. */
  readonly objective?: string | null
  /** The preview's MJPEG stream, which the live image watches: none unless told. */
  readonly preview?: boolean
  /** Jogs run until the test ends them; else each ends as it is asked. */
  readonly holdJogs?: boolean
}

const object = { type: 'object' } as const

function things(parts: ControlParts): Record<string, ServedThing> {
  const served: Record<string, ServedThing> = {}
  if (parts.stage !== false) {
    served.stage = {
      title: 'Stage',
      properties: {
        position: { ...object, observable: true, readOnly: true },
        moving: { type: 'boolean', observable: true, readOnly: true },
        state: { type: 'string', observable: true, readOnly: true },
        capabilities: { ...object, readOnly: true },
      },
      actions: {
        jog: { input: object, output: object },
        move_absolute: { input: object, output: object },
        move_relative: { input: object, output: object },
        move_to_origin: { output: object },
        set_zero_position: { output: object },
        home: { output: object },
        halt: { output: object },
      },
      events: { arrived: { data: object } },
      values: {
        position: { x: 0, y: 0, z: 0 },
        moving: false,
        state: 'idle',
        capabilities: stageCapabilities(parts.homes !== false),
      },
    }
  }
  if (parts.camera !== false) {
    served.camera = {
      title: 'Camera',
      properties: {
        exposure: { type: 'number' },
        gain: { type: 'number' },
        mode: { type: 'integer' },
        width: { type: 'integer' },
        config: { ...object, readOnly: true },
        capabilities: { ...object, readOnly: true },
        manual_camera_settings: { ...object, readOnly: true },
      },
      events: { configured: { data: object }, feature_set: { data: object } },
      values: {
        exposure: 10,
        gain: 1,
        mode: 0,
        width: 2048,
        config: CAMERA_CONFIG,
        capabilities: CAMERA_CAPABILITIES,
        manual_camera_settings: CAMERA_PANEL,
      },
    }
  }
  if (parts.light !== undefined && parts.light !== false) {
    served.illumination = {
      title: 'Illumination',
      properties: {
        led_on: { type: 'boolean', observable: true, readOnly: true },
        light: { type: 'array', observable: true, readOnly: true },
        capabilities: { ...object, readOnly: true },
      },
      actions: { set_led: { input: object, output: { type: 'boolean' } } },
      values: {
        led_on: false,
        light: [{ channel: 'transmitted', on: false, level: 0.5, colour_temperature_k: null }],
        capabilities: lightCapabilities(parts.light.dimmable),
      },
    }
  }
  if (parts.capture !== false) {
    served.capture = {
      title: 'Capture',
      properties: { frames: { type: 'integer' } },
      actions: { run: { input: object, output: object } },
      values: { frames: 1 },
    }
    served.gallery = {
      title: 'Gallery',
      actions: { details: { input: object, output: object } },
      events: { changed: { data: object } },
    }
  }
  if (parts.autofocus !== false) {
    served.autofocus = {
      title: 'Autofocus',
      properties: { range_um: { type: 'number' } },
      actions: { run: { input: object, output: object } },
      values: { range_um: 120 },
    }
  }
  if (parts.objective !== undefined) {
    served.objective = {
      title: 'Objective',
      properties: { current: { ...object, observable: true, readOnly: true } },
      values: { current: parts.objective === null ? null : { name: parts.objective } },
    }
  }
  if (parts.preview === true) {
    served.preview = { title: 'Preview', streams: ['mjpeg_stream'] }
  }
  served.settings = {
    title: 'Settings',
    actions: { read: { input: object, output: object } },
  }
  served.status = {
    title: 'Status',
    properties: { status: { ...object, readOnly: true } },
    values: { status: statusHeldBy() },
  }
  return served
}

/** A dataset's ID, by its number. */
export function datasetId(n: number): string {
  return `0000000${n}-0000-7000-8000-000000000000`
}

/** A capture's job, ended: it made dataset `n`. */
export function captureJob(n: number): CaptureJob {
  const dataset = datasetId(n)
  return {
    id: `job-${n}`,
    spec: { kind: 'capture', title: 'Capture', owner: 'app', lock: 'exclusive' },
    state: 'succeeded',
    progress: { fraction: 1, message: '' },
    result: {
      datasets: [dataset],
      artifacts: [],
      summary: 'Captured a frame',
      output: { dataset, kind: 'capture', frames: 1, missing: 0, downloads: [] },
    },
    submitted: '2026-12-23T10:00:00Z',
  }
}

/** Dataset `n` as the Gallery's details give it, named and with its downloads. */
export function details(n: number): Details {
  const dataset = datasetId(n)
  const at = `/api/v1/captures/${dataset}`
  return {
    entry: {
      card: {
        dataset,
        card_type: 'tetera.capture',
        name: `Capture ${n}`,
        kind: 'capture',
        state: 'complete',
        created: '2026-12-23T10:00:00Z',
        fields: [],
        actions: [],
        downloads: [
          {
            label: 'Picture (JPEG)',
            file: { of: 'artifact', name: 'preview.jpg' },
            secondary: false,
          },
          { label: 'Everything (ZIP)', file: { of: 'archive' }, secondary: true },
        ],
        viewer: { type: 'image', artifact: 'preview.jpg' },
        messages: [],
      },
      frames: 1,
      links: {
        thumbnail: `${at}/thumbnail`,
        downloads: [`${at}/artifacts/preview.jpg`, `${at}/zip`],
        viewer: `${at}/artifacts/preview.jpg`,
        delete: at,
      },
    },
  } as unknown as Details
}

/** The fake instrument, as the Control tab's tests drive it. */
export class ControlService extends Service {
  /** Each Thing's streams of events, by Thing. */
  readonly #events = new Map<string, FakeEventStream[]>()
  #answered = 0
  /** What the Gallery's details say, by dataset. */
  readonly described = new Map<string, Details>()
  /** The settings store's records, by owner: `{ version, values }`. */
  readonly kept = new Map<string, { version: number; values: unknown }>()
  /** The preview's MJPEG streams the page asked for, in order. */
  readonly #mjpeg: FakeMjpegStream[] = []

  constructor(parts: ControlParts = {}) {
    const served = things(parts)
    super(served)
    for (const [name, thing] of Object.entries(served)) {
      if (Object.keys(thing.events ?? {}).length === 0) continue
      this.server.routes.set(`GET /api/v1/${name}/events`, (request: Received) => {
        const stream = this.server.eventStream(request)
        this.#events.set(name, [...(this.#events.get(name) ?? []), stream])
        return stream.response
      })
    }
    if (parts.stage !== false && parts.holdJogs !== true) {
      this.answer('stage', 'jog', () => this.#ended('stage', 'jog', this.values.stage?.position))
    }
    if (parts.preview === true) {
      this.server.routes.set('GET /api/v1/preview/mjpeg_stream', (request: Received) => {
        const stream = this.server.mjpegStream(request)
        this.#mjpeg.push(stream)
        return stream.response
      })
    }
    this.answer('settings', 'read', () => {
      const asked = this.server.requests('POST /api/v1/settings/read').at(-1)
      const { owner } = JSON.parse(asked?.body ?? '{}') as { owner?: string }
      return this.#ended('settings', 'read', (owner && this.kept.get(owner)) ?? null)
    })
    if (parts.capture !== false) {
      this.answer('gallery', 'details', () => {
        const asked = this.server.requests('POST /api/v1/gallery/details').at(-1)
        const { dataset } = JSON.parse(asked?.body ?? '{}') as { dataset?: string }
        const found = dataset === undefined ? undefined : this.described.get(dataset)
        if (found === undefined) return json({ detail: `There is no dataset ${dataset}.` }, 404)
        return this.#ended('gallery', 'details', found)
      })
    }
  }

  /** An invocation that has ended, with `output`, as the answer to its request. */
  #ended(thing: string, action: string, output: unknown): Response {
    this.#answered += 1
    const record = invocationRecord(`${action}-${this.#answered}`, 'completed', {
      thing,
      actionName: action,
      output,
    })
    return json(record, 201)
  }

  /** The jogs asked for, in order: each as the stage was sent it. */
  jogs(): unknown[] {
    return this.server
      .requests('POST /api/v1/stage/jog')
      .map((request) => JSON.parse(request.body ?? 'null') as unknown)
  }

  /** The runs of `action` of `thing`, in order. */
  runsOf(thing: string, action: string): Run[] {
    return this.runs.filter((run) => run.thing === thing && run.action === action)
  }

  /** The stage at `position`, as it tells it. */
  at(position: Position): void {
    this.tell('stage', 'position', position)
  }

  /** Whether the live image watches the preview's stream. */
  watched(): boolean {
    return this.#mjpeg.some((stream) => stream.open)
  }

  /** Frame `n` on the preview's stream that is open: a JPEG the fake decoder reads as 640 × 480. */
  frame(n = 1): void {
    const open = this.#mjpeg.filter((stream) => stream.open).at(-1)
    if (open === undefined) throw new Error('no preview stream is open')
    open.push(jpeg(n))
  }

  /** The instrument's lock held for a job called `holder`, or free again. */
  holds(holder?: string): void {
    this.tell('status', 'status', statusHeldBy(holder))
  }

  /** The instrument's lock held by a move, for a moment, outside any job. */
  moves(): void {
    this.tell('status', 'status', statusMoving())
  }

  /** The stage doing `state`, as it tells it. */
  doing(state: StageState): void {
    this.tell('stage', 'state', state)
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

/** The tab mounted, with the shell's shortcuts. */
export interface MountedControl {
  readonly root: HTMLElement
  /** The shortcuts registered. */
  readonly shortcuts: ShortcutRegistry
  /** The first element matching `selector`, in the document; throws if none. */
  find<E extends Element = HTMLElement>(selector: string): E
  /** The elements matching `selector`, in the document. */
  all<E extends Element = HTMLElement>(selector: string): E[]
  /** Takes it out of the page, and stops the connection. */
  unmount(): void
}

/** `component` mounted in an app with Pinia, `service`'s client and the shell's shortcuts. */
export function mountControl(service: Service, component: Component): MountedControl {
  const root = document.createElement('div')
  document.body.append(root)
  let shortcuts: ShortcutRegistry | undefined
  const Host = defineComponent(() => {
    shortcuts = provideShortcuts()
    return () => h(component)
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
  if (shortcuts === undefined) throw new Error('the shortcuts were not provided')
  return {
    root,
    shortcuts,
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

/** The button named `label`, by its text or its `aria-label`, in `within`. */
export function button(label: string, within: ParentNode = document.body): HTMLButtonElement {
  const found = [...within.querySelectorAll<HTMLButtonElement>('button')].find(
    (b) => b.getAttribute('aria-label') === label || b.textContent?.trim() === label,
  )
  if (found === undefined) throw new Error(`no button ${label}`)
  return found
}

/** The field labelled `label` in the group named `legend`. */
export function field(legend: string, label: string): HTMLInputElement {
  const group = [...document.body.querySelectorAll('fieldset')].find(
    (set) => set.querySelector('legend')?.textContent?.trim() === legend,
  )
  if (group === undefined) throw new Error(`no group ${legend}`)
  const named = [...group.querySelectorAll('label')].find((l) => l.textContent?.trim() === label)
  const control = named === undefined ? null : document.getElementById(named.htmlFor)
  if (control === null) throw new Error(`no field ${label} in ${legend}`)
  return control as HTMLInputElement
}

/** A pointer's press or release of a button. */
export function pointer(type: 'pointerdown' | 'pointerup', at: Element): void {
  at.dispatchEvent(new PointerEvent(type, { button: 0, pointerId: 1, bubbles: true }))
}

/** A key pressed, or let go, at `at`: the window hears it as it bubbles. */
export function key(type: 'keydown' | 'keyup', name: string, at: Element = document.body): void {
  at.dispatchEvent(new KeyboardEvent(type, { key: name, bubbles: true, cancelable: true }))
}
