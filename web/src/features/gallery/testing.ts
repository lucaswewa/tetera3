// The Gallery in a unit test (P1.27): the fake service of P1.10 (src/api/testing.ts) with the
// `gallery` Thing as P1.19 serves it, over datasets a test lists: its card types and bulk action,
// its actions answered at once from them, its stream of events, which a test writes to, and the
// captures' routes; the other Things a card's action names, such as a workflow (P4.09); and a
// component mounted as the app has it, with Pinia, the fake service's client, the shell's
// shortcuts and a router at the tab's path.
import { createPinia, setActivePinia } from 'pinia'
import { createApp, defineComponent, h, reactive, type Component } from 'vue'
import { createMemoryHistory, createRouter, type Router } from 'vue-router'
import { Client, provideClient, useConnectionStore, type DataSchema } from '../../api'
import {
  ROOT,
  describeThing,
  fakeServer,
  invocationRecord,
  json,
  problem,
  type FakeEventStream,
  type FakeServer,
  type Received,
} from '../../api/testing'
import type { ThingDescription } from '../../api'
import { provideShortcuts } from '../../app/shortcuts'
import type {
  BulkAction,
  CardType,
  Changed,
  Deleted,
  Details,
  Entry,
  FrameItem,
  Kind,
} from './cards'
import { frameBytes, type FrameShape } from './raw'

/** The kinds, in their order, with their standard card types' titles and symbols (ADR-0010). */
const STANDARD: readonly (readonly [Kind, string, string])[] = [
  ['capture', 'Capture', 'photo_camera'],
  ['burst', 'Burst', 'burst_mode'],
  ['stack', 'Z-stack', 'stacks'],
  ['scan', 'Scan', 'grid_on'],
  ['sequence', 'Sequence', 'timelapse'],
  ['result', 'Result', 'auto_awesome'],
]

/** The standard card types, as `card_types` gives them, in part: each kind's, shown whole. */
export const CARD_TYPES: readonly CardType[] = STANDARD.map(([kind, title, icon]) => ({
  name: kind,
  title,
  icon,
  kinds: [kind],
  workflow: null,
  fields: [{ label: 'Taken', value: { from: 'created' } }],
  actions: [],
  downloads: [{ label: 'Everything (ZIP)', file: { of: 'archive' }, secondary: false }],
  viewer: { type: 'frames' },
}))

/** The bulk action P1.19's gallery offers. */
export const DELETE_SELECTED: BulkAction = {
  label: 'Delete',
  icon: 'delete',
  thing: 'gallery',
  action: 'delete_data',
  confirm: 'Delete the datasets selected? They can’t be got back.',
}

/** Dataset `n`'s ID: they sort as the store's do, the newest the greatest. */
export function datasetId(n: number): string {
  return `0193f000-0000-7000-8000-${String(n).padStart(12, '0')}`
}

/** What a test says of a dataset, beyond its number. */
export interface EntryParts {
  readonly kind?: Kind
  /** The card type it is shown with: its kind's standard one, unless told. */
  readonly cardType?: string
  readonly name?: string
  readonly state?: Entry['card']['state']
  readonly frames?: number
  readonly planned?: number | null
  readonly thumbnail?: boolean
  readonly viewer?: Entry['card']['viewer']
  readonly actions?: Entry['card']['actions']
  readonly downloads?: readonly { label: string; secondary?: boolean }[]
  readonly messages?: Entry['card']['messages']
}

/** Dataset `n`'s entry, as `list_data` gives it: a capture, begun at minute `n`, unless told. */
export function entry(n: number, parts: EntryParts = {}): Entry {
  const id = datasetId(n)
  const at = `/api/v1/captures/${id}`
  const kind = parts.kind ?? 'capture'
  const created = `2026-12-22T10:${String(n % 60).padStart(2, '0')}:00Z`
  const downloads = parts.downloads ?? [{ label: 'Everything (ZIP)' }]
  const viewer = parts.viewer ?? { type: 'frames' }
  return {
    card: {
      dataset: id,
      card_type: parts.cardType ?? kind,
      name: parts.name ?? `Capture ${n}`,
      kind,
      state: parts.state ?? 'complete',
      created,
      thumbnail: parts.thumbnail === false ? null : 'thumbnail.jpg',
      fields: [
        { label: 'Size', value: { type: 'text', value: '64 × 48 px' } },
        { label: 'Taken', value: { type: 'time', value: created } },
      ],
      actions: parts.actions ?? [],
      downloads: downloads.map(({ label, secondary = false }) => ({
        label,
        file: label === 'Metadata' ? { of: 'metadata' } : { of: 'archive' },
        secondary,
      })),
      viewer,
      messages: parts.messages ?? [],
    },
    frames: parts.frames ?? 1,
    planned: parts.planned ?? null,
    links: {
      thumbnail: parts.thumbnail === false ? null : `${at}/thumbnail`,
      downloads: downloads.map(({ label }) =>
        label === 'Metadata' ? `${at}/metadata` : `${at}/zip`,
      ),
      viewer:
        viewer.type === 'none'
          ? null
          : viewer.type === 'frames'
            ? `${at}/frames/{index}/preview`
            : `${at}/artifacts/${viewer.artifact}`,
      delete: at,
    },
  }
}

/** A small frame's shape. */
export const SHAPE: FrameShape = { format: { kind: 'mono8' }, width: 4, height: 2 }

/** A workflow's `run`'s input, as the service describes it (`RunInput`): its settings and three more. */
export const RUN_INPUT: DataSchema = {
  type: 'object',
  properties: {
    project: { type: 'string' },
    settings: { type: 'object' },
    title: { type: 'string' },
    owner: { type: 'string' },
  },
  additionalProperties: false,
}

/** An object, as a schema says it with nothing more. */
const ANY_OBJECT: DataSchema = { type: 'object' }

/** An action of another Thing: its input's schema, and its answer to an input, or a problem. */
export interface OtherAction {
  readonly input?: DataSchema
  readonly answer: (input: Record<string, unknown>) => unknown
}

/** The fake service, with the gallery's datasets, as a Gallery's test drives it. */
export class GalleryService {
  readonly server: FakeServer
  readonly client: Client
  /** The card types it offers. */
  cardTypes: readonly CardType[] = CARD_TYPES
  /** What the selection offers. */
  bulkActions: readonly BulkAction[] = [DELETE_SELECTED]
  /** Its datasets, the newest first. */
  datasets: Entry[] = []
  /** The datasets being written: deleting one is refused, or kept. */
  readonly busy = new Set<string>()
  /** Each dataset's frames' shape, for `details`. */
  readonly shapes = new Map<string, FrameShape>()
  /** Which frames have a preview, by dataset: every one unless told. */
  readonly previews = new Map<string, (index: number) => boolean>()
  /** An action that fails, with the problem's detail, by name. */
  readonly failing = new Map<string, string>()
  /** The next invocation of an action, by name, answered only once the test lets it go. */
  readonly #held = new Map<string, Promise<void>>()
  /** Each dataset's frames' records, by frame: none unless told. */
  readonly records = new Map<string, (index: number) => Record<string, unknown>>()
  /** Each stream of the gallery's events that the page opened, in order. */
  readonly streams: FakeEventStream[] = []
  /** The Things' descriptions, by name: the gallery's, and any other a test adds. */
  readonly #descriptions: Record<string, ThingDescription> = {}
  #invocations = 0

  constructor(datasets: Entry[] = []) {
    this.datasets = datasets
    const description = describeThing('gallery', {
      properties: {
        card_types: { type: 'array', readOnly: true },
        bulk_actions: { type: 'array', readOnly: true },
      },
      actions: Object.fromEntries(
        ['list_data', 'details', 'frames', 'delete_data', 'delete_all_data'].map((name) => [
          name,
          { input: { type: 'object' }, output: { type: 'object' } },
        ]),
      ),
      events: { changed: { data: { type: 'object' } } },
    })
    this.#descriptions.gallery = description
    this.server = fakeServer({
      'GET /api/v1/things/': () =>
        json(
          Object.fromEntries(
            Object.keys(this.#descriptions).map((name) => [name, `${ROOT}${name}/`]),
          ),
        ),
      'GET /api/v1/thing_descriptions/': () => json(this.#descriptions),
      'GET /api/v1/gallery/card_types': () => json(this.cardTypes),
      'GET /api/v1/gallery/bulk_actions': () => json(this.bulkActions),
      'GET /api/v1/gallery/events': (request) => {
        const stream = this.server.eventStream(request)
        this.streams.push(stream)
        return stream.response
      },
    })
    const actions: Record<string, (input: Record<string, unknown>) => unknown> = {
      list_data: (input) => this.#list(input),
      details: (input) => this.#details(String(input.dataset)),
      frames: (input) =>
        this.#frames(String(input.dataset), Number(input.from), Number(input.count)),
      delete_data: (input) => this.#delete(input.datasets as string[]),
      delete_all_data: (input) => this.#deleteAll(input.card_types as string[]),
    }
    for (const [name, act] of Object.entries(actions)) {
      this.server.routes.set(`POST /api/v1/gallery/${name}`, async (request) => {
        const input = JSON.parse(request.body ?? '{}') as Record<string, unknown>
        const failing = this.failing.get(name)
        if (failing !== undefined) return problem(400, 'Bad Request', failing)
        this.#invocations += 1
        const id = `00000000-0000-4000-8000-${String(this.#invocations).padStart(12, '0')}`
        // What it answers is what the datasets were as it was asked.
        const output = act(input)
        const held = this.#held.get(name)
        this.#held.delete(name)
        await held
        return json(
          invocationRecord(id, 'completed', { thing: 'gallery', actionName: name, input, output }),
          201,
        )
      })
    }
    this.client = new Client({ root: ROOT, fetch: this.#fetch })
  }

  /**
   * Thing `name`, with `actions`, as a card's action names it: described, and each action answered
   * at once with a completed invocation of its answer, or its answer itself if that is a problem.
   * Added before the page is mounted, as the connection reads the descriptions as it starts.
   */
  addThing(name: string, actions: Readonly<Record<string, OtherAction>>): void {
    this.#descriptions[name] = describeThing(name, {
      actions: Object.fromEntries(
        Object.entries(actions).map(([action, { input }]) => [
          action,
          { input: input ?? ANY_OBJECT, output: ANY_OBJECT },
        ]),
      ),
    })
    for (const [action, { answer }] of Object.entries(actions)) {
      this.server.routes.set(`POST /api/v1/${name}/${action}`, async (request) => {
        const input = JSON.parse(request.body ?? '{}') as Record<string, unknown>
        const output = answer(input)
        if (output instanceof Response) return output
        const held = this.#held.get(action)
        this.#held.delete(action)
        await held
        this.#invocations += 1
        const id = `00000000-0000-4000-8000-${String(this.#invocations).padStart(12, '0')}`
        return json(
          invocationRecord(id, 'completed', { thing: name, actionName: action, input, output }),
          201,
        )
      })
    }
  }

  /** The inputs action `action` of Thing `thing` was invoked with, in order. */
  inputsOf(thing: string, action: string): Record<string, unknown>[] {
    return this.server
      .requests(`POST /api/v1/${thing}/${action}`)
      .map((request) => JSON.parse(request.body ?? '{}') as Record<string, unknown>)
  }

  /**
   * Holds the answer to the next invocation of action `name`; or to the next frame's raw pixels
   * asked for, as `raw`, or frame `n`'s, as `raw/n`: it comes when the function returned is called.
   */
  hold(name: string): () => void {
    let release = () => {}
    this.#held.set(name, new Promise<void>((resolve) => (release = resolve)))
    return () => release()
  }

  /** The inputs `name` was invoked with, in order. */
  inputs(name: string): Record<string, unknown>[] {
    return this.server
      .requests(`POST /api/v1/gallery/${name}`)
      .map((request) => JSON.parse(request.body ?? '{}') as Record<string, unknown>)
  }

  /** Whether a stream of the gallery's events is open. */
  get followed(): boolean {
    return this.streams.some((stream) => stream.open)
  }

  /** The gallery tells `change`, on each stream of its events open. */
  send(change: Changed): void {
    for (const stream of this.streams) if (stream.open) stream.send(change, 'changed')
  }

  /** The types a dataset's card is shown with: its own. */
  #shown(names: readonly string[]): Entry[] {
    return names.length === 0
      ? this.datasets
      : this.datasets.filter((one) => names.includes(one.card.card_type))
  }

  #list(input: Record<string, unknown>) {
    const names = (input.card_types as string[] | undefined) ?? []
    const offset = Number(input.offset ?? 0)
    const limit = Number(input.limit ?? 50)
    const shown = this.#shown(names)
    return { entries: shown.slice(offset, offset + limit), total: shown.length, offset }
  }

  #details(id: string): Details {
    const one = this.datasets.find((d) => d.card.dataset === id)
    if (one === undefined) throw new Error(`no dataset ${id}`)
    return {
      entry: one,
      dataset: {
        id,
        project: '0193f000-0000-7000-8000-000000000000',
        name: one.card.name,
        kind: one.card.kind,
        state: one.card.state,
        created: one.card.created,
        frames: one.frames,
        planned: one.planned,
        artifacts: 0,
        bytes: 1000,
        shape: this.shapes.get(id) ?? SHAPE,
      },
      spec: { name: one.card.name, kind: one.card.kind },
      artifacts: [],
    } as unknown as Details
  }

  #frames(id: string, from: number, count: number): FrameItem[] {
    const one = this.datasets.find((d) => d.card.dataset === id)
    const at = `/api/v1/captures/${id}/frames`
    const preview = this.previews.get(id) ?? (() => true)
    const frames = one?.frames ?? 0
    return Array.from({ length: Math.max(0, Math.min(count, frames - from)) }, (_, i) => {
      const index = from + i
      return {
        frame: { index, meta: {}, record: this.records.get(id)?.(index) ?? {} },
        raw: `${at}/${index}`,
        preview: preview(index) ? `${at}/${index}/preview` : null,
      } as unknown as FrameItem
    })
  }

  #delete(ids: readonly string[]): Deleted {
    const kept = ids.filter((id) => this.busy.has(id))
    const deleted = ids.filter((id) => !this.busy.has(id))
    this.datasets = this.datasets.filter((d) => !deleted.includes(d.card.dataset))
    return { deleted, kept: kept.map((dataset) => ({ dataset, reason: 'busy: being written' })) }
  }

  #deleteAll(names: readonly string[]): Deleted {
    if (names.length === 0) return { deleted: [], kept: [] }
    return this.#delete(this.#shown(names).map((d) => d.card.dataset))
  }

  /**
   * The fake service's `fetch`, with the captures' routes, whose paths hold a dataset's ID:
   * `DELETE captures/{id}`, refused while the dataset is being written, and a frame's raw pixels.
   */
  readonly #fetch: typeof globalThis.fetch = async (input, init = {}) => {
    const url = new URL(String(input instanceof Request ? input.url : input))
    const deleting = /^\/api\/v1\/captures\/([^/]+)$/.exec(url.pathname)
    const raw = /^\/api\/v1\/captures\/([^/]+)\/frames\/(\d+)$/.exec(url.pathname)
    if (init.method === 'DELETE' && deleting !== null) {
      this.server.received.push(received(url, init))
      const id = deleting[1] ?? ''
      if (this.busy.has(id)) return problem(409, 'Conflict', 'it is being written')
      this.datasets = this.datasets.filter((d) => d.card.dataset !== id)
      return new Response(null, { status: 204 })
    }
    if ((init.method ?? 'GET') === 'GET' && raw !== null) {
      this.server.received.push(received(url, init))
      const shape = this.shapes.get(raw[1] ?? '') ?? SHAPE
      const bytes = rawFrame(shape, Number(raw[2]))
      // Held as that frame's, or as any frame's.
      const name = this.#held.has(`raw/${raw[2]}`) ? `raw/${raw[2]}` : 'raw'
      const held = this.#held.get(name)
      this.#held.delete(name)
      await held
      return new Response(bytes, { headers: { 'Content-Type': 'application/octet-stream' } })
    }
    return this.server.fetch(input, init)
  }
}

/** Frame `index`'s raw pixels, as the store keeps them: byte `i` is `16 i + index`, modulo 256. */
export function rawFrame(shape: FrameShape, index = 0): Uint8Array<ArrayBuffer> {
  return new Uint8Array(frameBytes(shape) ?? 0).map((_, i) => (i * 16 + index) % 256)
}

function received(url: URL, init: RequestInit): Received {
  return {
    url,
    method: init.method ?? 'GET',
    headers: new Headers(init.headers),
    body: typeof init.body === 'string' ? init.body : undefined,
    signal: init.signal ?? undefined,
  }
}

/** A component mounted with the fake service's client. */
export interface MountedGallery {
  readonly root: HTMLElement
  readonly props: Record<string, unknown>
  /** What it emitted, by event: each time, its arguments. */
  readonly emitted: Record<string, unknown[][]>
  /** The router, at the tab's path unless told. */
  readonly router: Router
  /** The first element matching `selector`, in the document; throws if none. */
  find<E extends Element = HTMLElement>(selector: string): E
  /** The elements matching `selector`, in the document. */
  all<E extends Element = HTMLElement>(selector: string): E[]
  /** Takes it out of the page, and stops the connection. */
  unmount(): void
}

/** The tab's route as P1.11's router has it, `#/gallery/<section>`, and a stub for every other. */
function galleryRouter(): Router {
  const Stub = defineComponent(() => () => h('h1', 'Another tab'))
  return createRouter({
    history: createMemoryHistory(),
    routes: [
      { path: '/gallery/:section?', name: 'gallery', component: Stub },
      { path: '/:unknown(.*)*', name: 'other', component: Stub },
    ],
  })
}

/**
 * `component` with `props`, mounted in an app with Pinia, `service`'s client, the shell's
 * shortcuts and a router at `path` provided. A `dataset` among the props is bound as `v-model`
 * binds it, to what the component emits.
 */
export function mountGallery(
  service: GalleryService,
  component: Component,
  props: Record<string, unknown> = {},
  path = '/gallery',
): MountedGallery {
  const root = document.createElement('div')
  document.body.append(root)
  const state = reactive({ ...props })
  const emitted: Record<string, unknown[][]> = {}
  const heard =
    (name: string) =>
    (...args: unknown[]) =>
      (emitted[name] ??= []).push(args)
  const bound = 'dataset' in props
  const Host = defineComponent(() => {
    provideShortcuts()
    return () =>
      h(component, {
        ...state,
        onClose: heard('close'),
        ...(bound
          ? {
              'onUpdate:dataset': (id: unknown) => {
                heard('update:dataset')(id)
                state.dataset = id
              },
            }
          : {}),
      })
  })
  const router = galleryRouter()
  void router.push(path)
  const app = createApp(Host)
  const pinia = createPinia()
  app.use(pinia)
  app.use(router)
  provideClient(app, service.client)
  setActivePinia(pinia)
  app.mount(root)
  const all = <E extends Element = HTMLElement>(selector: string): E[] => [
    ...document.body.querySelectorAll<E>(selector),
  ]
  return {
    root,
    props: state,
    emitted,
    router,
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
