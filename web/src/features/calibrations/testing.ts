// The calibrations in a unit test (P3.12): P1.12's fake service (src/server-ui/testing.ts) with
// the Things Settings' calibrations draw, as the simulator serves them: the settings store,
// whose `read` answers each record it keeps by its owner; the camera, the stage, the light, the
// preview's live node and the simulation; and each calibration's workflow, whose runs a test
// ends. The records kept are those the server wrote in a run on the simulator, which the
// end-to-end tests seed (web/e2e/features/calibrations/records).
import { expect } from 'vitest'
import {
  describeThing,
  invocationRecord,
  json,
  problem,
  type FakeEventStream,
  type Received,
} from '../../api/testing'
import { Service, type Run, type ServedThing } from '../../server-ui/testing'
import { until } from '../../ui/testing'

/** A record as the settings store keeps it. */
export interface KeptRecord {
  readonly version: number
  readonly values: unknown
}

/** The records the server wrote on the simulator, by their files' names. */
const FILES = import.meta.glob<KeptRecord>('../../../e2e/features/calibrations/records/*.json', {
  eager: true,
  import: 'default',
})

/** A record of the server's, by its file's name: `camera`, `stage`… */
function written(name: string): KeptRecord {
  const found = Object.entries(FILES).find(([path]) => path.endsWith(`/${name}.json`))?.[1]
  if (found === undefined) throw new Error(`no record ${name}.json`)
  return structuredClone(found)
}

/** Each calibration's record, as the server wrote it, by its owner. */
export function records(): Record<string, KeptRecord> {
  return {
    'calibration.camera': written('camera'),
    'calibration.background': written('background'),
    'calibration.sets': written('sets'),
    'calibration.stage': written('stage'),
    'calibration.camera_stage_mapping': written('mapping'),
  }
}

/** A format of the simulated camera's. */
const FORMATS = [
  { kind: 'bayer16', pattern: 'RGGB', significant_bits: 12 },
  { kind: 'bayer16', pattern: 'RGGB', significant_bits: 16 },
  { kind: 'bayer8', pattern: 'RGGB' },
]

/** The simulated camera's capabilities, its formats `formats`. */
export function cameraCapabilities(formats: readonly unknown[] = FORMATS) {
  const mode = (id: number, name: string, width: number, field: unknown, pixel: number) => ({
    id,
    name,
    width,
    height: (width * 3) / 4,
    field,
    formats: formats.map((format) => ({ format, max_fps: 15, exposure_ms: {} })),
    pixel_um: pixel,
  })
  return {
    model: 'Tetera simulated camera',
    serial: null,
    modes: [
      mode(0, 'full', 1600, { kind: 'full' }, 2.4),
      mode(1, 'binned 2 × 2', 800, { kind: 'binned', binning: { x: 2, y: 2 } }, 4.8),
      mode(2, 'binned 4 × 4', 400, { kind: 'binned', binning: { x: 4, y: 4 } }, 9.6),
    ],
  }
}

/** The simulated camera's `config` as it starts, in part, with `changes`. */
export function cameraConfig(changes: Readonly<Record<string, unknown>> = {}) {
  return {
    mode: 0,
    format: FORMATS[0],
    binning: { x: 1, y: 1 },
    roi: null,
    exposure: 15.57,
    gain: 1,
    ...changes,
  }
}

/** A monochrome camera's formats. */
export const MONOCHROME = [{ kind: 'mono16', significant_bits: 12 }, { kind: 'mono8' }]

/** The simulated stage's capabilities, x travelling `x` µm either way. */
export function stageCapabilities(x = 50_000) {
  const axis = (name: string, half: number) => ({
    axis: name,
    travel: { min: -half, max: half },
    max_speed: 20_000,
    acceleration: 200_000,
  })
  return {
    model: 'Tetera simulated stage (grblHAL-like)',
    axes: [axis('x', x), axis('y', 37_500), axis('z', 5_000)],
    resolution: 0.3125,
    home: { x: 0, y: 0, z: 0 },
  }
}

/** The ISP's denoisers, as `live_nodes` lists them, with the other nodes the simulator has. */
export const LIVE_NODES = [
  { node: 'tetera.crop', version: '1.0.0', summary: 'A crop.', parameters: {}, by: 'tetera' },
  {
    node: 'tetera.isp.bilateral',
    version: '1.0.0',
    summary: 'The bilateral filter.',
    parameters: {
      type: 'object',
      properties: {
        sigma_spatial: { type: 'number', minimum: 0, maximum: 3.5, default: 1 },
        sigma_range: { type: 'number', minimum: 0, maximum: 1, default: 0.02 },
        significant_bits: { type: ['integer', 'null'], minimum: 1, maximum: 16, default: null },
      },
    },
    by: 'tetera.nodes-isp',
  },
  {
    node: 'tetera.isp.temporal_mean',
    version: '1.0.0',
    summary: 'The exact mean of the last frames.',
    parameters: {
      type: 'object',
      properties: { window: { type: 'integer', minimum: 1, maximum: 64, default: 4 } },
    },
    by: 'tetera.nodes-isp',
  },
]

/** The calibrations' workflows, each a Thing whose `run` starts a job. */
export const WORKFLOWS = [
  'camera_calibration',
  'background_detection',
  'dark',
  'flat',
  'white_balance',
  'colour_matrix',
  'range_of_motion',
  'recentre',
  'backlash',
  'camera_stage_mapping',
] as const

/** Which Things the fake service serves, and how. */
export interface CalibrationParts {
  /** The records kept, by owner: the server's, all of them, unless told. */
  readonly records?: Readonly<Record<string, KeptRecord>>
  /** Whether the settings store is served: it is unless told. */
  readonly settings?: boolean
  /** The camera's formats, the simulator's unless told; and its mode, exposure and gain. */
  readonly formats?: readonly unknown[]
  readonly mode?: number
  /** Its `config`: the simulator's unless told; none served if `null`. */
  readonly config?: unknown
  readonly exposure?: number
  readonly gain?: number | null
  /** The stage's x travel either way, µm; its compensation, in steps. */
  readonly travel?: number
  readonly backlash?: { readonly x: number; readonly y: number; readonly z: number }
  /** Whether the light is served, and on. */
  readonly light?: boolean
  readonly lit?: boolean
  /** Whether the simulation is served: it is unless told. */
  readonly simulation?: boolean
  /** The live view's node now, and its failure. */
  readonly liveNode?: unknown
  readonly liveNodeError?: unknown
  /** The workflows served: all, unless told. */
  readonly workflows?: readonly string[]
}

/** The Things served, as `parts` asks. */
function things(parts: CalibrationParts): Record<string, ServedThing> {
  const served: Record<string, ServedThing> = {}
  if (parts.settings !== false) {
    served.settings = { actions: { read: { input: { type: 'object' } } } }
  }
  served.camera = {
    properties: {
      capabilities: { type: 'object', readOnly: true },
      mode: { type: 'integer' },
      ...(parts.config === null ? {} : { config: { type: 'object', readOnly: true } }),
      exposure: { type: 'number' },
      gain: { type: 'number' },
    },
    // What it tells as its configuration changes (P1.17), on its stream of events.
    events: { configured: { data: { type: 'object' } }, feature_set: { data: { type: 'object' } } },
    values: {
      capabilities: cameraCapabilities(parts.formats),
      mode: parts.mode ?? 0,
      config: parts.config ?? cameraConfig({ mode: parts.mode ?? 0 }),
      exposure: parts.exposure ?? 15.57,
      gain: parts.gain === undefined ? 1 : parts.gain,
    },
  }
  served.stage = {
    properties: {
      capabilities: { type: 'object', readOnly: true },
      backlash_steps: { type: 'object' },
    },
    actions: { move_relative: { input: { type: 'object' } }, set_zero_position: {} },
    values: {
      capabilities: stageCapabilities(parts.travel),
      backlash_steps: parts.backlash ?? { x: 0, y: 0, z: 0 },
    },
  }
  if (parts.light !== false) {
    served.illumination = {
      properties: { light: { type: 'array', readOnly: true, observable: true } },
      actions: { set_led: { input: { type: 'object' } } },
      values: {
        light: [{ channel: 'transmitted', on: parts.lit ?? true, level: 1 }],
      },
    }
  }
  served.preview = {
    properties: {
      live_node: { type: 'object' },
      live_nodes: { type: 'array', readOnly: true },
      live_node_error: { type: 'object', readOnly: true, observable: true },
    },
    values: {
      live_node: parts.liveNode ?? null,
      live_nodes: LIVE_NODES,
      live_node_error: parts.liveNodeError ?? null,
    },
  }
  if (parts.simulation !== false) {
    served.simulation = {
      properties: { sample_type: { type: 'string' } },
      values: { sample_type: 'blobs' },
    }
  }
  for (const workflow of parts.workflows ?? WORKFLOWS) {
    served[workflow] = { actions: { run: { input: { type: 'object' } } } }
  }
  return served
}

/** The fake service, as the calibrations' tests drive it. */
export class CalibrationService extends Service {
  /** The records the settings store keeps, by owner. */
  readonly kept: Record<string, KeptRecord>
  /** The owners each `read` asked for, in order. */
  readonly asked: string[] = []
  /** Why each `read` fails, if it does. */
  readFails: string | undefined
  /** The camera's streams of events open. */
  readonly #cameraEvents: FakeEventStream[] = []

  constructor(parts: CalibrationParts = {}) {
    const served = things(parts)
    super(served)
    this.kept = { ...(parts.records ?? records()) }
    this.server.routes.set('POST /api/v1/settings/read', (request: Received) => {
      const input = JSON.parse(request.body ?? '{}') as { owner?: string }
      const owner = input.owner ?? ''
      this.asked.push(owner)
      if (this.readFails !== undefined) {
        return problem(500, 'Internal Server Error', this.readFails)
      }
      const output = this.kept[owner] ?? null
      const id = `read-${this.asked.length}`
      return json(
        invocationRecord(id, 'completed', { thing: 'settings', actionName: 'read', input, output }),
        201,
      )
    })
    this.server.routes.set('GET /api/v1/camera/events', (request: Received) => {
      const stream = this.server.eventStream(request)
      this.#cameraEvents.push(stream)
      return stream.response
    })
    this.server.routes.set('POST /api/v1/preview/live_node/reset', () => {
      this.values.preview!.live_node = null
      return new Response(null, { status: 204 })
    })
    // A workflow's runs that haven't ended, as another window's are listed: none.
    for (const workflow of parts.workflows ?? WORKFLOWS) {
      this.server.routes.set(`GET /api/v1/${workflow}/run`, () => json([]))
    }
    const descriptions = Object.fromEntries(
      Object.entries(served).map(([name, thing]) => [name, describeThing(name, thing)]),
    )
    this.server.routes.set('GET /api/v1/thing_descriptions/', () => json(descriptions))
  }

  /**
   * Sets the camera's configuration otherwise, with `changes`, and tells it, as `configured`,
   * once its events are followed.
   */
  async configure(changes: Readonly<Record<string, unknown>>): Promise<void> {
    await until(() =>
      expect(
        this.#cameraEvents.some((stream) => stream.open),
        'its events followed',
      ).toBe(true),
    )
    const config = { ...(this.values.camera!.config as object), ...changes }
    this.values.camera!.config = config
    for (const stream of this.#cameraEvents) if (stream.open) stream.send(config, 'configured')
  }

  /** How many times the camera's `config` was read. */
  get configReads(): number {
    return this.server.requests('GET /api/v1/camera/config').length
  }

  /** How many times the record of `owner` was read. */
  readsOf(owner: string): number {
    return this.asked.filter((one) => one === owner).length
  }

  /** The runs of `thing`'s `action`, in order. */
  runsOf(thing: string, action = 'run'): Run[] {
    return this.runs.filter((run) => run.thing === thing && run.action === action)
  }

  /** The run of `thing`'s `action` numbered `index` from 0, once it has started. */
  started(thing: string, action = 'run', index = 0): Promise<Run> {
    return until(() => {
      const found = this.runsOf(thing, action)[index]
      expect(found, `${thing}'s ${action}, its run ${index}`).toBeDefined()
      return found!
    })
  }
}

/** A job as a workflow's run ends with it: its summary said. */
export function job(summary: string) {
  return {
    id: '01a2c3b5-0461-739e-97aa-4cc5fdb5ed12',
    state: 'completed',
    result: { datasets: [], artifacts: [], summary, output: null },
    error: null,
  }
}

/** The button named `label`, by its text, in `within`: throws if none. */
export function button(label: string, within: ParentNode = document.body): HTMLButtonElement {
  const found = [...within.querySelectorAll<HTMLButtonElement>('button')].find(
    (b) => b.textContent?.trim() === label || b.getAttribute('aria-label') === label,
  )
  if (found === undefined) throw new Error(`no button ${label}`)
  return found
}

/** The open dialog titled `title`: throws if none. */
export function dialog(title: string): HTMLElement {
  const found = [...document.querySelectorAll<HTMLElement>('[role="dialog"]')].find(
    (d) => d.querySelector('h2')?.textContent?.trim() === title,
  )
  if (found === undefined) throw new Error(`no dialog ${title}`)
  return found
}

/** The text of `element`, its spaces made one. */
export function text(element: Element | null | undefined): string {
  return (element?.textContent ?? '').replace(/\s+/g, ' ').trim()
}

/** Each notice in `within`: its title, without its tone's hidden word, then its text. */
export function notices(within: ParentNode = document.body): string[] {
  return [...within.querySelectorAll('.notice')].map((notice) => {
    const title = notice.querySelector('.title')
    const tone = text(title?.querySelector('.visually-hidden'))
    const titled = text(title).slice(tone.length).trim()
    return [titled, text(notice.querySelector('.text'))].filter((one) => one !== '').join(' ')
  })
}
