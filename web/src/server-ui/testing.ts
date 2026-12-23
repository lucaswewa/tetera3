// Panels in a unit test (P1.12): a component mounted as the app has it, with Pinia and P1.10's
// client of a fake service (src/api/testing.ts), on happy-dom; and that service's Things,
// described as teta-wot describes them, their values kept, read, written, refused and told on
// their streams, and their actions' runs, which a test ends.
import { createPinia, setActivePinia } from 'pinia'
import { createApp, defineComponent, h, type Component } from 'vue'
import { Client, provideClient, useConnectionStore, type InvocationRecord } from '../api'
import type { InvocationStatus } from '../api/invocation'
import {
  ROOT,
  describeThing,
  fakeServer,
  invocationRecord,
  json,
  type FakeEventStream,
  type FakeServer,
  type FakeThing,
  type Received,
} from '../api/testing'

/** A Thing the fake service serves: its affordances, and its properties' first values. */
export interface ServedThing extends FakeThing {
  readonly values?: Readonly<Record<string, unknown>>
}

/** One run of an action, which the test ends. */
export class Run {
  readonly thing: string
  readonly action: string
  /** Its input, as the body of its request. */
  readonly input: unknown
  record: InvocationRecord

  constructor(thing: string, action: string, id: string, input: unknown) {
    this.thing = thing
    this.action = action
    this.input = input
    this.record = invocationRecord(id, 'running', { thing, actionName: action, input })
  }

  /** A message in its log. */
  log(message: string): void {
    const entry = {
      message,
      levelname: 'INFO',
      levelno: 20,
      lineno: 1,
      filename: 'action.py',
      created: '2026-12-22T10:00:00.500Z',
    }
    this.record = { ...this.record, log: [...this.record.log, entry] }
  }

  /** Ends it: completed with `output`, or else with its problem. */
  end(status: InvocationStatus, output: unknown = null, detail?: string): void {
    const error = detail === undefined ? null : { title: 'Error', status: 500, detail }
    this.record = { ...this.record, status, output, error, timeCompleted: '2026-12-22T10:00:01Z' }
  }
}

/** The fake service, as a panel's test drives it. */
export class Service {
  readonly server: FakeServer
  readonly client: Client
  /** Each Thing's properties' values, by Thing, as the service keeps them. */
  readonly values: Record<string, Record<string, unknown>> = {}
  /** Each action's runs, in order. */
  readonly runs: Run[] = []
  /** The streams of changes open, by Thing. */
  readonly #streams = new Map<string, FakeEventStream[]>()
  /** The writes it refuses, by `thing/property`: why. */
  readonly #refusals = new Map<string, string>()
  /** What it answers an action's request with, other than a run, by `thing/action`. */
  readonly #answers = new Map<string, () => Response>()

  constructor(things: Readonly<Record<string, ServedThing>>) {
    const descriptions = Object.fromEntries(
      Object.entries(things).map(([name, thing]) => [name, describeThing(name, thing)]),
    )
    this.server = fakeServer({
      'GET /api/v1/things/': () =>
        json(Object.fromEntries(Object.keys(things).map((name) => [name, `${ROOT}${name}/`]))),
      'GET /api/v1/thing_descriptions/': () => json(descriptions),
    })
    for (const [name, thing] of Object.entries(things)) this.#serve(name, thing)
    this.client = new Client({ root: ROOT, fetch: this.server.fetch })
  }

  #serve(name: string, thing: ServedThing): void {
    const values = (this.values[name] = { ...thing.values })
    const routes = this.server.routes
    for (const [property, schema] of Object.entries(thing.properties ?? {})) {
      const path = `/api/v1/${name}/${property}`
      routes.set(`GET ${path}`, () => json(values[property] ?? null))
      if (schema.readOnly === true) continue
      routes.set(`PUT ${path}`, (request: Received) => {
        const why = this.#refusals.get(`${name}/${property}`)
        if (why !== undefined) {
          const detail = [{ loc: ['body'], msg: `Value error, ${why}`, type: 'value_error' }]
          return json({ detail }, 422)
        }
        values[property] = JSON.parse(request.body ?? 'null')
        if (schema.observable === true) this.tell(name, property, values[property])
        return new Response(null, { status: 201 })
      })
    }
    if (Object.values(thing.properties ?? {}).some((p) => p.observable === true)) {
      routes.set(`GET /api/v1/${name}/properties`, (request: Received) => {
        const stream = this.server.eventStream(request)
        this.#streams.set(name, [...(this.#streams.get(name) ?? []), stream])
        return stream.response
      })
    }
    for (const action of Object.keys(thing.actions ?? {})) {
      routes.set(`POST /api/v1/${name}/${action}`, (request: Received) => {
        const answer = this.#answers.get(`${name}/${action}`)
        if (answer !== undefined) return answer()
        const id = `run-${this.runs.length + 1}`
        const input: unknown = request.body === undefined ? undefined : JSON.parse(request.body)
        const run = new Run(name, action, id, input)
        this.runs.push(run)
        const path = `/api/v1/action_invocations/${id}`
        routes.set(`GET ${path}`, () => json(run.record))
        routes.set(`DELETE ${path}`, () => {
          if (run.record.status !== 'running') return json({ detail: 'It has ended.' }, 503)
          run.end('cancelled')
          return new Response(null, { status: 204 })
        })
        return json(run.record, 201)
      })
    }
  }

  /** Refuses each write of `property` of `thing`, for `why`; `undefined` takes them again. */
  refuse(thing: string, property: string, why: string | undefined): void {
    if (why === undefined) this.#refusals.delete(`${thing}/${property}`)
    else this.#refusals.set(`${thing}/${property}`, why)
  }

  /** Answers each request to run `action` of `thing` with `answer`, rather than a run. */
  answer(thing: string, action: string, answer: () => Response): void {
    this.#answers.set(`${thing}/${action}`, answer)
  }

  /** Changes `property` of `thing`, and tells its streams, as a Thing does that changes it. */
  tell(thing: string, property: string, value: unknown): void {
    ;(this.values[thing] ??= {})[property] = value
    for (const stream of this.#streams.get(thing) ?? []) {
      if (stream.open) stream.send(value, property)
    }
  }

  /** Whether a stream of `thing`'s changes is open. */
  observed(thing: string): boolean {
    return (this.#streams.get(thing) ?? []).some((stream) => stream.open)
  }

  /** The values written to `property` of `thing`, in order, refused ones too. */
  writes(thing: string, property: string): unknown[] {
    return this.server
      .requests(`PUT /api/v1/${thing}/${property}`)
      .map((request) => JSON.parse(request.body ?? 'null'))
  }

  /** How many times `property` of `thing` was read. */
  reads(thing: string, property: string): number {
    return this.server.requests(`GET /api/v1/${thing}/${property}`).length
  }
}

/** A component mounted in an app with the fake service's client. */
export interface Mounted {
  /** Its element's root, in the document. */
  readonly root: HTMLElement
  /** How many times it asked for its panel to be read again. */
  readonly refreshes: () => number
  /** The first element matching `selector`, in it or in a portal of its; throws if none. */
  find<E extends Element = HTMLElement>(selector: string): E
  /** The elements matching `selector`, in it or in a portal of its. */
  all<E extends Element = HTMLElement>(selector: string): E[]
  /** Takes it out of the page, and stops the connection. */
  unmount(): void
}

/** `component` with `props`, mounted in an app with Pinia and `service`'s client provided. */
export function mountWith(
  service: Service,
  component: Component,
  props: Record<string, unknown> = {},
): Mounted {
  const root = document.createElement('div')
  document.body.append(root)
  let refreshes = 0
  const Host = defineComponent(
    () => () => h(component, { ...props, onRefresh: () => (refreshes += 1) }),
  )
  const app = createApp(Host)
  const pinia = createPinia()
  app.use(pinia)
  provideClient(app, service.client)
  setActivePinia(pinia)
  app.mount(root)
  // Its root is in the page's body, and so is what it puts in a portal.
  const all = <E extends Element = HTMLElement>(selector: string): E[] => [
    ...document.body.querySelectorAll<E>(selector),
  ]
  return {
    root,
    refreshes: () => refreshes,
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

/** Types `text` into `input`, as a reader does, and tells it so. */
export function type(input: HTMLInputElement | HTMLTextAreaElement, text: string): void {
  input.value = text
  input.dispatchEvent(new Event('input', { bubbles: true }))
}
