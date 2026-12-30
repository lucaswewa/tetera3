// The calibration wizard in a unit test (P3.09): the fake service of P1.12's panels' tests
// (src/server-ui/testing.ts), with the Things the wizard uses as the service serves them, in the
// parts it uses: the settings store's `read`, answered at once from the records a test keeps;
// `system`'s start; the stage, whose moves end as they are asked, its `axis_inverted` written;
// the camera, which tells each configuration it applies, as its `configured` does (P1.17); the
// calibrations' workflows and `autofocus`, whose runs a test ends; the light, if
// asked for, switched at once; and the simulator's truth, if asked for. And the records, built
// as the service writes them, and the wizard mounted as the shell has it.
import { createPinia, setActivePinia } from 'pinia'
import { createApp, defineComponent, h, type Component } from 'vue'
import { provideClient, useConnectionStore } from '../../api'
import { invocationRecord, json, type FakeEventStream, type Received } from '../../api/testing'
import { Service, type Run, type ServedThing } from '../../server-ui/testing'
import { OWNERS, type RecordName } from './records'

const object = { type: 'object' } as const

/** When the fake service started, unless a test says otherwise. */
export const STARTED = '2026-12-29T08:00:00Z'

/** The stage's capabilities: 0.1 µm steps, each axis 20 mm of travel but z, 6 mm. */
export const STAGE_CAPABILITIES = {
  model: 'Simulated stage',
  axes: [
    { axis: 'x', travel: { min: -10_000, max: 10_000 }, max_speed: 2000, acceleration: 5000 },
    { axis: 'y', travel: { min: -10_000, max: 10_000 }, max_speed: 2000, acceleration: 5000 },
    { axis: 'z', travel: { min: -3000, max: 3000 }, max_speed: 500, acceleration: 2000 },
  ],
  resolution: 0.1,
  home: null,
}

/** The camera's capabilities, its model and serial as a setup names them. */
export const CAMERA_CAPABILITIES = {
  model: 'Simulated camera',
  serial: 'SIM-0001',
  modes: [{ id: 0, name: 'full', width: 1280, height: 960, field: null, formats: [], pixel_um: 3 }],
}

/** The camera's setup as a record keeps it, mode 0 unless told. */
export function setup(mode = 0, binning = 1): Record<string, unknown> {
  return {
    camera: 'Simulated camera',
    serial: 'SIM-0001',
    mode,
    format: { kind: 'bayer8', pattern: 'RGGB' },
    binning: { x: binning, y: binning },
    roi: null,
    width: 1280 / binning,
    height: 960 / binning,
    objective: null,
  }
}

/**
 * The configuration the camera applied, as its `config` serves it (P1.17): `setup()`'s, binned
 * `binning` times and in `format` where told.
 */
export function config(
  binning = 1,
  format: unknown = { kind: 'bayer8', pattern: 'RGGB' },
): Record<string, unknown> {
  return {
    mode: 0,
    format,
    binning: { x: binning, y: binning },
    binning_mode: 'sum',
    roi: null,
    exposure: 10,
    exposure_auto: 'off',
    gain: 1,
    white_balance: null,
    white_balance_auto: 'off',
    frame_rate: null,
    trigger: 'free_run',
  }
}

/** The stage as a record keeps it, for the capabilities above. */
export const STAGE_ID = {
  model: 'Simulated stage',
  step_um: 0.1,
  travel_um: { x: 20_000, y: 20_000, z: 6000 },
}

/** An axis's range: an end found by the image unless told, at ±`half` µm. */
function axisRange(half: number, min = 'image', max = 'image'): Record<string, unknown> {
  return {
    min: { at_um: -half, found: min },
    max: { at_um: half, found: max },
    travel_um: 2 * half,
    travel_steps: 20 * half,
    middle_um: 0,
    check_um: 20,
    um_per_px: 0.5,
    focus: null,
  }
}

/** `calibration.stage`: its range measured and its z confirmed unless told. */
export function stageRecord(
  parts: {
    range?: boolean
    z?: { seen: 'up' | 'down'; inverted: boolean } | null
    maxX?: string
  } = {},
): Record<string, unknown> {
  const z = parts.z === undefined ? { seen: 'up' as const, inverted: false } : parts.z
  return {
    stage: STAGE_ID,
    range:
      parts.range === false
        ? null
        : {
            setup: setup(),
            made: '2026-12-29T09:10:00Z',
            framing: {},
            x: axisRange(600, 'image', parts.maxX ?? 'image'),
            y: axisRange(500),
            recentred: '2026-12-29T09:12:00Z',
          },
    backlash: null,
    z_direction:
      z === null
        ? null
        : {
            made: '2026-12-29T09:00:00Z',
            seen: z.seen,
            was_inverted: z.seen === 'down' ? !z.inverted : z.inverted,
            inverted: z.inverted,
          },
  }
}

/** `calibration.camera`, made with `mode`: its steps all run. */
export function cameraRecord(mode = 0): Record<string, unknown> {
  return {
    setup: setup(mode),
    made: '2026-12-29T09:20:00Z',
    exposure: {
      exposure: 25,
      gain: 1.5,
      level: 0.7,
      target: 0.7,
      tolerance: 0.05,
      percentile: 99.9,
      camera_auto: false,
      frames: 3,
    },
    steps: [
      { workflow: 'white_balance', outcome: 'ran', summary: 'Balanced the colours.', output: null },
      { workflow: 'flat', outcome: 'ran', summary: 'Took a flat at 25 ms.', output: null },
      { workflow: 'background_detection', outcome: 'skipped', reason: 'not_registered' },
    ],
  }
}

/** `calibration.background`, made with `mode`. */
export function backgroundRecord(mode = 0): Record<string, unknown> {
  return {
    setup: setup(mode),
    made: '2026-12-29T09:21:00Z',
    binning: 4,
    width: 320,
    height: 240,
    monochrome: false,
    white: [200, 200, 200],
    field: {},
    cells: [],
    texture: 0.01,
    detection: { detector: 'texture', tolerance: 3, coverage: 0.3 },
  }
}

/** `calibration.camera_stage_mapping`, made with `mode`: one move left out, unsure. */
export function mappingRecord(mode = 0): Record<string, unknown> {
  return {
    setup: setup(mode),
    made: '2026-12-29T09:30:00Z',
    image_to_stage: [
      [0.5, 0],
      [0, 0.5],
    ],
    step_um: 0.1,
    geometry: { pixel_um: 0.5, rotation_deg: -1.25, mirrored: false, anisotropy: 0, skew_deg: 0 },
    residual: 0.31,
    axes: [],
    moves: [
      {
        axis: 'x',
        run: 0,
        stage: { x: 50, y: 0 },
        shift: { x: 100, y: 0 },
        ratio: 9,
        left_out: null,
      },
      {
        axis: 'x',
        run: 1,
        stage: { x: -50, y: 0 },
        shift: { x: 0, y: 0 },
        ratio: 1,
        left_out: 'unsure',
      },
    ],
  }
}

/** A master's place, as the sets' index names it. */
const master = { version: 1, number: 0, raster: { kind: 'mosaic', width: 1280, height: 960 } }
const measured = { at: '2026-12-29T09:25:00Z', version: 1, report: {} }

/** `calibration.sets`: the set for `mode`'s setup, with its darks, and its flat waiting or not. */
export function setsRecord(
  parts: { mode?: number; darks?: number; flat?: 'waiting' | 'ready' | 'none' } = {},
): Record<string, unknown> {
  const { mode = 0, darks = 1, flat = 'ready' } = parts
  const dark = { exposure_ms: 25, gain: 1.5, master, measured }
  return {
    sets: [
      {
        id: 1,
        setup: setup(mode),
        versions: [
          {
            version: 1,
            created: '2026-12-29T09:25:00Z',
            darks: Array.from({ length: darks }, () => dark),
            flat:
              flat === 'none'
                ? null
                : {
                    exposure_ms: 25,
                    gain: 1.5,
                    master,
                    dark: flat === 'ready' ? master : null,
                    measured,
                  },
          },
        ],
      },
    ],
  }
}

/** Every record, made: nothing to calibrate. */
export function everyRecord(): Partial<Record<RecordName, Record<string, unknown>>> {
  return {
    stage: stageRecord(),
    camera: cameraRecord(),
    background: backgroundRecord(),
    mapping: mappingRecord(),
    sets: setsRecord(),
  }
}

/** A workflow's job, ended well: what it said it did, and what it gave back. */
export function job(summary: string, output: unknown = null): unknown {
  return {
    id: '00000000-0000-7000-8000-000000000001',
    spec: { kind: 'workflow', title: 'A calibration', owner: 'app', lock: 'exclusive' },
    state: 'succeeded',
    progress: { fraction: 1, message: '' },
    result: { datasets: [], artifacts: [], summary, output },
    submitted: '2026-12-29T09:00:00Z',
  }
}

/** The workflows the wizard runs, and those its tasks need served. */
export const WORKFLOWS = [
  'z_direction',
  'range_of_motion',
  'recentre',
  'camera_calibration',
  'dark',
  'flat',
  'camera_stage_mapping',
  'autofocus',
] as const

/** What the fake instrument has. */
export interface WizardParts {
  /** The workflows served: all of them unless told. */
  readonly workflows?: readonly string[]
  /** The light: none unless told. */
  readonly light?: boolean
  /** The simulator's Thing: none unless told; its stage's z reversed if told. */
  readonly simulation?: boolean | { readonly zReversed: boolean }
  /** When the service started, as `system` says: {@link STARTED} unless told; none for null. */
  readonly started?: string | null
  /** The records kept, by name. */
  readonly records?: Partial<Record<RecordName, Record<string, unknown>>>
  /** Whether the stage's z is inverted now. */
  readonly zInverted?: boolean
}

function things(parts: WizardParts): Record<string, ServedThing> {
  const served: Record<string, ServedThing> = {
    settings: {
      title: 'Settings',
      properties: { owners: { type: 'array', readOnly: true } },
      actions: { read: { input: object, output: object } },
      values: { owners: [] },
    },
    system: {
      title: 'System',
      properties: parts.started === null ? {} : { started: { type: 'string', readOnly: true } },
      values: { started: parts.started ?? STARTED },
    },
    stage: {
      title: 'Stage',
      properties: {
        position: { ...object, observable: true, readOnly: true },
        capabilities: { ...object, readOnly: true },
        axis_inverted: { ...object },
      },
      actions: {
        move_relative: { input: object, output: object },
        set_zero_position: { output: object },
      },
      values: {
        position: { x: 0, y: 0, z: 0 },
        capabilities: STAGE_CAPABILITIES,
        axis_inverted: { x: false, y: false, z: parts.zInverted ?? false },
      },
    },
    camera: {
      title: 'Camera',
      properties: {
        capabilities: { ...object, readOnly: true },
        mode: { type: 'integer' },
        config: { ...object, readOnly: true },
        exposure: { type: 'number' },
        gain: { type: 'number' },
      },
      events: { configured: { data: object } },
      values: {
        capabilities: CAMERA_CAPABILITIES,
        mode: 0,
        config: config(),
        exposure: 10,
        gain: 1,
      },
    },
  }
  for (const name of parts.workflows ?? WORKFLOWS) {
    served[name] = { title: name, actions: { run: { input: object, output: object } } }
  }
  if (parts.light === true) {
    served.illumination = {
      title: 'Illumination',
      properties: {
        led_on: { type: 'boolean', observable: true, readOnly: true },
        capabilities: { ...object, readOnly: true },
      },
      actions: { set_led: { input: object, output: { type: 'boolean' } } },
      values: {
        led_on: true,
        capabilities: { model: 'A light', channels: [{ name: 'transmitted', dimmable: true }] },
      },
    }
  }
  if (parts.simulation !== undefined && parts.simulation !== false) {
    served.simulation = {
      title: 'Simulation',
      properties: {
        simulated: { ...object, readOnly: true },
        sample_loaded: { type: 'boolean', readOnly: true },
        stage_truth: { ...object, readOnly: true },
      },
      actions: {
        remove_sample: { output: { type: 'null' } },
        load_sample: { output: { type: 'null' } },
      },
      values: {
        simulated: { stage: true, camera: true },
        sample_loaded: true,
        stage_truth: { position: { x: 0, y: 0, z: 0 } },
      },
    }
  }
  return served
}

/** The fake instrument, as the wizard's tests drive it. */
export class WizardService extends Service {
  /** The records kept, by owner. */
  readonly kept = new Map<string, { version: number; values: unknown }>()
  readonly #zReversed: boolean
  #answered = 0
  /** Each Thing's streams of events, by Thing. */
  readonly #events = new Map<string, FakeEventStream[]>()

  constructor(parts: WizardParts = {}) {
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
    // The camera's exposure, gain and mode are written through its configuration, as the
    // service writes them: a write taken is applied, and told.
    for (const name of ['mode', 'exposure', 'gain']) {
      const key = `PUT /api/v1/camera/${name}`
      const write = this.server.routes.get(key) as (request: Received) => Response
      this.server.routes.set(key, (request: Received) => {
        const answer = write(request)
        if (answer.ok) this.configure({ [name]: this.values.camera![name] })
        return answer
      })
    }
    const simulation = parts.simulation
    this.#zReversed = typeof simulation === 'object' && simulation.zReversed
    for (const [name, values] of Object.entries(parts.records ?? {})) {
      this.keep(name as RecordName, values)
    }
    this.answer('settings', 'read', () => {
      const asked = this.server.requests('POST /api/v1/settings/read').at(-1)
      const { owner } = JSON.parse(asked?.body ?? '{}') as { owner?: string }
      return this.#ended('settings', 'read', this.kept.get(owner ?? '') ?? null)
    })
    this.answer('stage', 'move_relative', () => {
      const asked = this.server.requests('POST /api/v1/stage/move_relative').at(-1)
      const by = JSON.parse(asked?.body ?? '{}') as { x?: number; y?: number; z?: number }
      const at = this.values.stage?.position as { x: number; y: number; z: number }
      const to = { x: at.x + (by.x ?? 0), y: at.y + (by.y ?? 0), z: at.z + (by.z ?? 0) }
      this.tell('stage', 'position', to)
      const truth = this.values.simulation?.stage_truth as { position: typeof to } | undefined
      if (truth !== undefined) {
        const z = truth.position.z + (this.#zReversed ? -1 : 1) * (by.z ?? 0)
        this.values.simulation!.stage_truth = { position: { ...truth.position, z } }
      }
      return this.#ended('stage', 'move_relative', to)
    })
    this.answer('stage', 'set_zero_position', () =>
      this.#ended('stage', 'set_zero_position', { x: 0, y: 0, z: 0 }),
    )
    this.answer('illumination', 'set_led', () => {
      const asked = this.server.requests('POST /api/v1/illumination/set_led').at(-1)
      const { led_on } = JSON.parse(asked?.body ?? '{}') as { led_on?: boolean }
      this.tell('illumination', 'led_on', led_on === true)
      return this.#ended('illumination', 'set_led', true)
    })
    for (const action of ['remove_sample', 'load_sample']) {
      this.answer('simulation', action, () => {
        this.values.simulation!.sample_loaded = action === 'load_sample'
        return this.#ended('simulation', action, null)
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

  /**
   * Applies `changes` to the camera's configuration, as the camera does: `config`, and the
   * properties read from it, are what it applied, and its `configured` tells it, whole.
   */
  configure(changes: Readonly<Record<string, unknown>>): void {
    const camera = this.values.camera!
    const applied = { ...(camera.config as Record<string, unknown>), ...changes }
    camera.config = applied
    for (const name of ['mode', 'exposure', 'gain']) camera[name] = applied[name]
    this.event('camera', 'configured', applied)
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

  /** Keeps record `name` with `values`, of `version`, 1 unless told. */
  keep(name: RecordName, values: unknown, version = 1): void {
    this.kept.set(OWNERS[name], { version, values })
  }

  /** The runs of `action` of `thing`, in order. */
  runsOf(thing: string, action = 'run'): Run[] {
    return this.runs.filter((run) => run.thing === thing && run.action === action)
  }

  /** The bodies of the requests to `action` of `thing`, in order. */
  asked(thing: string, action: string): unknown[] {
    return this.server
      .requests(`POST /api/v1/${thing}/${action}`)
      .map((request: Received) => JSON.parse(request.body ?? 'null') as unknown)
  }
}

/** A component mounted as the shell has it, with Pinia and the fake service's client. */
export interface MountedWizard {
  /** Its element's root, in the document. */
  readonly root: HTMLElement
  /** The first element matching `selector`, in the document; throws if none. */
  find<E extends Element = HTMLElement>(selector: string): E
  /** The elements matching `selector`, in the document. */
  all<E extends Element = HTMLElement>(selector: string): E[]
  /** Takes it out of the page, and stops the connection. */
  unmount(): void
}

/** `component` with `props` mounted in an app with Pinia and `service`'s client provided. */
export function mountWizard(
  service: Service,
  component: Component,
  props: Record<string, unknown> = {},
): MountedWizard {
  const root = document.createElement('div')
  document.body.append(root)
  const app = createApp(defineComponent(() => () => h(component, props)))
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

/** The dialog open with `title`, if one is. */
export function dialog(title: string): HTMLElement | undefined {
  return [...document.querySelectorAll<HTMLElement>('[role="dialog"]')].find(
    (one) => one.querySelector('h2')?.textContent?.trim() === title,
  )
}

/** The button labelled `label` in `within`, the document unless told; throws if none. */
export function button(label: string, within: ParentNode = document): HTMLButtonElement {
  const found = [...within.querySelectorAll('button')].find(
    (one) => one.textContent?.trim() === label,
  )
  if (found === undefined) throw new Error(`there is no button “${label}”`)
  return found
}
