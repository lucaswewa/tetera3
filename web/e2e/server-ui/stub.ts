// The service, as the panels' tests have it (P1.12): a stub of teta-wot on a port the system
// picks, which the test's cookie names to the dev server (vite.config.ts), so the dev server
// sends the page's requests on to it. It serves the fixture Thing, whose panel (fixture.json)
// has every element, and the Things the panel names: their descriptions as teta-wot writes
// them, their properties read, written and observed, their actions run until the test ends
// them, and the camera's small stream, its frames given by the test. A stub, not the service:
// the service serves no device Thing before P1.17, and a route that Playwright fulfils can't
// hold a stream open.
import { test as base } from '@playwright/test'
import { readFileSync } from 'node:fs'
import { createServer, type IncomingMessage, type Server, type ServerResponse } from 'node:http'
import type { AddressInfo } from 'node:net'

/** The cookie that names a test's service to the dev server, by its port on 127.0.0.1. */
const COOKIE = 'tetera-service'

/** Where teta-wot serves the API. */
const PREFIX = '/api/v1'

/** The fixture panel, with every element. */
export const FIXTURE: unknown = JSON.parse(
  readFileSync(new URL('./fixture.json', import.meta.url), 'utf8'),
)

/** A property: its schema's type, and whether it is observed or only read. */
interface Property {
  readonly type: 'boolean' | 'integer' | 'number' | 'string' | 'object'
  readonly observable?: boolean
  readonly readOnly?: boolean
}

/** A Thing the stub serves: its properties and their first values, actions and streams. */
interface StubThing {
  readonly properties: Readonly<Record<string, Property>>
  readonly values: Readonly<Record<string, unknown>>
  readonly actions?: readonly string[]
  readonly streams?: readonly string[]
}

/** The Things, as the fixture panel binds them. */
const THINGS: Readonly<Record<string, StubThing>> = {
  fixture: {
    properties: {
      settings_ui: { type: 'object', readOnly: true },
      exposure_ms: { type: 'number', observable: true },
      frames: { type: 'integer' },
      gamma: { type: 'number' },
      denoise: { type: 'boolean', observable: true },
      mode: { type: 'string', observable: true },
      dataset_name: { type: 'string' },
      notes: { type: 'string' },
      interval_s: { type: 'number' },
      fraction_done: { type: 'number', readOnly: true },
      sites_done: { type: 'integer', readOnly: true },
      sensor_temperature: { type: 'number', readOnly: true },
      keep_preview: { type: 'boolean' },
    },
    values: {
      settings_ui: FIXTURE,
      exposure_ms: 20,
      frames: 10,
      gamma: 1,
      denoise: true,
      mode: 'live',
      dataset_name: 'Slide 1',
      notes: 'Stained with eosin.',
      interval_s: 3725,
      fraction_done: 0.4,
      sites_done: 12,
      sensor_temperature: 21.456,
      keep_preview: false,
    },
    actions: ['autofocus', 'capture'],
  },
  stage: {
    properties: {
      position: { type: 'object', readOnly: true },
      moving: { type: 'boolean', observable: true, readOnly: true },
    },
    values: { position: { x: 1250, y: -300, z: 40 }, moving: false },
    actions: ['halt'],
  },
  camera: { properties: {}, values: {}, streams: ['lores_mjpeg_stream'] },
}

/** Thing `name`'s description, as teta-wot's HTTP binding writes it. */
function describe(name: string, thing: StubThing, origin: string): object {
  const path = `${PREFIX}/${name}/`
  const properties = Object.fromEntries(
    Object.entries(thing.properties).map(([property, { type, observable, readOnly }]) => {
      const href = `${path}${property}`
      const forms: object[] = [
        { href, op: readOnly === true ? ['readproperty'] : ['readproperty', 'writeproperty'] },
      ]
      if (observable === true) {
        forms.push({ href, op: ['observeproperty', 'unobserveproperty'], subprotocol: 'sse' })
      }
      const affordance = { type, title: property, readOnly: readOnly === true, forms }
      return [property, observable === true ? { ...affordance, observable: true } : affordance]
    }),
  )
  const actions = Object.fromEntries(
    (thing.actions ?? []).map((action) => [
      action,
      {
        title: action,
        input: { type: 'object', title: `${action}_input` },
        output: { type: 'null', title: `${action}_output` },
        synchronous: false,
        forms: [
          { href: `${path}${action}`, op: ['invokeaction'] },
          { href: `${PREFIX}/action_invocations/{id}`, op: ['queryaction', 'cancelaction'] },
        ],
      },
    ]),
  )
  const observed = Object.values(thing.properties).some((p) => p.observable === true)
  return {
    title: name,
    base: `${origin}/`,
    properties,
    actions,
    links: (thing.streams ?? []).map((stream) => ({
      href: `${path}${stream}`,
      rel: 'alternate',
      type: 'multipart/x-mixed-replace',
    })),
    forms: observed
      ? [
          {
            href: `${path}properties`,
            op: ['observeallproperties', 'unobserveallproperties'],
            subprotocol: 'sse',
          },
        ]
      : [],
  }
}

/** A message an action logged, as teta-wot writes it. */
interface LogRecord {
  message: string
  levelname: string
  levelno: number
  lineno: number
  filename: string
  created: string
}

/** An invocation's record, as teta-wot writes it. */
interface InvocationRecord {
  status: 'running' | 'completed' | 'error' | 'cancelled'
  id: string
  action: string
  href: string
  timeRequested: string
  timeStarted: string
  timeCompleted: string | null
  input: unknown
  output: unknown
  log: LogRecord[]
  error: { title: string; status: number; detail: string } | null
}

/** One run of an action, which the test ends. */
export class Run {
  readonly thing: string
  readonly action: string
  readonly record: InvocationRecord

  constructor(thing: string, action: string, id: string, input: unknown, origin: string) {
    this.thing = thing
    this.action = action
    this.record = {
      status: 'running',
      id,
      action: `${PREFIX}/${thing}/${action}`,
      href: `${origin}${PREFIX}/action_invocations/${id}`,
      timeRequested: '2026-12-22T10:00:00.000',
      timeStarted: '2026-12-22T10:00:00.010',
      timeCompleted: null,
      input,
      output: null,
      log: [],
      error: null,
    }
  }

  /** Its input, as its request's body had it. */
  get input(): unknown {
    return this.record.input
  }

  /** A message in its log. */
  log(message: string): void {
    this.record.log.push({
      message,
      levelname: 'INFO',
      levelno: 20,
      lineno: 1,
      filename: 'action.py',
      created: '2026-12-22T10:00:00.500',
    })
  }

  /** Ends it: completed, with `output`. */
  complete(output: unknown = null): void {
    Object.assign(this.record, {
      status: 'completed',
      output,
      timeCompleted: '2026-12-22T10:00:01.000',
    })
  }
}

/** The stub. */
export class Stub {
  readonly #server: Server
  readonly #values: Record<string, Record<string, unknown>> = {}
  readonly #written: { thing: string; property: string; value: unknown }[] = []
  readonly #refusals = new Map<string, string>()
  readonly #changes = new Map<string, Set<ServerResponse>>()
  readonly #frames = new Set<ServerResponse>()
  #frame: Buffer | undefined
  /** Each action's runs, in order. */
  readonly runs: Run[] = []

  private constructor() {
    for (const [name, thing] of Object.entries(THINGS)) this.#values[name] = { ...thing.values }
    this.#server = createServer((request, response) => {
      this.#answer(request, response).catch((error: unknown) => {
        if (!response.headersSent) response.writeHead(500, { 'Content-Type': 'text/plain' })
        response.end(String(error))
      })
    })
  }

  /** A stub, listening on a port the system picks. */
  static async start(): Promise<Stub> {
    const stub = new Stub()
    await new Promise<void>((resolve) => stub.#server.listen(0, '127.0.0.1', resolve))
    return stub
  }

  /** Its port. */
  get port(): number {
    return (this.#server.address() as AddressInfo).port
  }

  get #origin(): string {
    return `http://127.0.0.1:${this.port}`
  }

  /** Stops it, its streams and all. */
  async stop(): Promise<void> {
    this.#server.closeAllConnections()
    await new Promise((resolve) => this.#server.close(resolve))
  }

  /** The values written to `property` of `thing`, in order, refused ones too. */
  writes(thing: string, property: string): unknown[] {
    return this.#written
      .filter((w) => w.thing === thing && w.property === property)
      .map((w) => w.value)
  }

  /** The value of `property` of `thing`, as it keeps it. */
  value(thing: string, property: string): unknown {
    return this.#values[thing]?.[property]
  }

  /** Refuses each write of `property` of `thing`, for `why`; `undefined` takes them again. */
  refuse(thing: string, property: string, why: string | undefined): void {
    if (why === undefined) this.#refusals.delete(`${thing}/${property}`)
    else this.#refusals.set(`${thing}/${property}`, why)
  }

  /** Changes `property` of `thing`, and tells its streams, as a Thing does that changes it. */
  tell(thing: string, property: string, value: unknown): void {
    const values = (this.#values[thing] ??= {})
    values[property] = value
    if (THINGS[thing]?.properties[property]?.observable !== true) return
    for (const stream of this.#changes.get(thing) ?? []) {
      stream.write(`event: ${property}\ndata: ${JSON.stringify(value)}\n\n`)
    }
  }

  /** Gives the camera's stream `jpeg`, and sends it to each who watches; again with none given. */
  frame(jpeg?: Buffer): void {
    if (jpeg !== undefined) this.#frame = jpeg
    for (const stream of this.#frames) this.#sendFrame(stream)
  }

  #sendFrame(stream: ServerResponse): void {
    const jpeg = this.#frame
    if (jpeg === undefined) return
    stream.write(`--frame\r\nContent-Type: image/jpeg\r\nContent-Length: ${jpeg.length}\r\n\r\n`)
    stream.write(jpeg)
    stream.write('\r\n')
  }

  async #answer(request: IncomingMessage, response: ServerResponse): Promise<void> {
    const path = new URL(request.url ?? '/', this.#origin).pathname
    const method = request.method ?? 'GET'
    const json = (body: unknown, status = 200) => {
      response.writeHead(status, { 'Content-Type': 'application/json' })
      response.end(body === undefined ? '' : JSON.stringify(body))
    }
    if (method === 'GET' && path === `${PREFIX}/things/`) {
      return json(
        Object.fromEntries(Object.keys(THINGS).map((n) => [n, `${this.#origin}${PREFIX}/${n}/`])),
      )
    }
    if (method === 'GET' && path === `${PREFIX}/thing_descriptions/`) {
      return json(
        Object.fromEntries(
          Object.entries(THINGS).map(([n, thing]) => [n, describe(n, thing, this.#origin)]),
        ),
      )
    }
    const invocation = new RegExp(`^${PREFIX}/action_invocations/([\\w-]+)$`).exec(path)
    if (invocation !== null) {
      const run = this.runs.find((r) => r.record.id === invocation[1])
      if (run === undefined) return json({ detail: 'Not Found' }, 404)
      if (method === 'GET') return json(run.record)
      if (method === 'DELETE') {
        if (run.record.status !== 'running') return json({ detail: 'It has ended.' }, 503)
        Object.assign(run.record, { status: 'cancelled', timeCompleted: '2026-12-22T10:00:01.000' })
        response.writeHead(204).end()
        return
      }
    }
    const [, name, part] = new RegExp(`^${PREFIX}/([\\w.]+)/(\\w+)$`).exec(path) ?? []
    const thing = name === undefined ? undefined : THINGS[name]
    if (thing === undefined || name === undefined || part === undefined) {
      return json({ detail: 'Not Found' }, 404)
    }
    if (method === 'GET' && part === 'properties') return this.#follow(name, response)
    if (method === 'GET' && thing.streams?.includes(part) === true) {
      response.writeHead(200, { 'Content-Type': 'multipart/x-mixed-replace; boundary=frame' })
      // The dev server's proxy sends the headers on only with the body's first bytes: a
      // preamble, which a reader skips, opens the stream before its first frame.
      response.write('\r\n')
      this.#frames.add(response)
      response.once('close', () => this.#frames.delete(response))
      this.#sendFrame(response)
      return
    }
    const property = thing.properties[part]
    if (property !== undefined && method === 'GET') return json(this.#values[name]?.[part] ?? null)
    if (property !== undefined && method === 'PUT' && property.readOnly !== true) {
      const value: unknown = JSON.parse(await body(request))
      this.#written.push({ thing: name, property: part, value })
      const why = this.#refusals.get(`${name}/${part}`)
      if (why !== undefined) {
        return json(
          { detail: [{ loc: ['body'], msg: `Value error, ${why}`, type: 'value_error' }] },
          422,
        )
      }
      this.tell(name, part, value)
      response.writeHead(201).end()
      return
    }
    if (method === 'POST' && thing.actions?.includes(part) === true) {
      const text = await body(request)
      const id = `00000000-0000-4000-8000-${String(this.runs.length + 1).padStart(12, '0')}`
      const run = new Run(name, part, id, text === '' ? null : JSON.parse(text), this.#origin)
      this.runs.push(run)
      return json(run.record, 201)
    }
    return json({ detail: 'Method Not Allowed' }, 405)
  }

  /** The stream of `name`'s changes, open until the page goes. */
  #follow(name: string, response: ServerResponse): void {
    response.writeHead(200, { 'Content-Type': 'text/event-stream', 'Cache-Control': 'no-cache' })
    // A comment, as teta-wot's keep-alives are, so the dev server's proxy sends the headers on.
    response.write(': open\n\n')
    const streams = this.#changes.get(name) ?? new Set()
    this.#changes.set(name, streams)
    streams.add(response)
    response.once('close', () => streams.delete(response))
  }
}

/** A request's body, as text. */
async function body(request: IncomingMessage): Promise<string> {
  const chunks: Buffer[] = []
  for await (const chunk of request) chunks.push(chunk as Buffer)
  return Buffer.concat(chunks).toString('utf8')
}

/** The panels' tests' `test`: each with a stub of its own, named by its cookie. */
export const test = base.extend<{ stub: Stub }>({
  stub: async ({ context, baseURL }, use) => {
    if (baseURL === undefined)
      throw new Error('the tests have no baseURL: see playwright.config.ts')
    const stub = await Stub.start()
    await context.addCookies([{ name: COOKIE, value: String(stub.port), url: baseURL }])
    try {
      await use(stub)
    } finally {
      await stub.stop()
    }
  },
})

export { expect } from '@playwright/test'
