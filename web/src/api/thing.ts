/**
 * One Thing on the service, used through its description (ADR-0022), after microscope's
 * consumed Thing (its ADR-0014): its properties read, written, reset and observed, its actions
 * invoked and followed, its events subscribed to, and its streams' URLs.
 *
 * A browser opens six connections to a service at a time over HTTP/1.1, and each stream of events
 * holds one, so a Thing's observations and events share as few as can be. Where its description
 * gives its own socket, `{thing}/ws`, as teta-wot does each observable property and each event,
 * they share that socket, which holds none (`socket.ts`). Where it gives none, its observations
 * share one stream, its `observeallproperties`, and its events another, its `subscribeallevents`,
 * each open only while something follows it.
 */
import { markRaw } from 'vue'
import type { Client, RequestOptions, StreamListener } from './client'
import type { ApiError } from './errors'
import {
  Invocation,
  finish,
  type FollowOptions,
  type InvocationRecord,
  type InvocationSummary,
} from './invocation'
import type { Followed, SocketListener } from './socket'
import type { SseMessage } from './sse'
import {
  BINARY,
  MJPEG,
  findForm,
  findLink,
  findSocketForm,
  performs,
  resolve,
  socketUrl,
  type Form,
  type Link,
  type ThingDescription,
} from './td'

/** How an observation, or a subscription, is followed. Each part is optional. */
export interface ObserveOptions {
  /** Stops it, as the returned function does. */
  signal?: AbortSignal | undefined
  /** Its stream is open: what was missed while it wasn't is to be read now. */
  onOpen?: (() => void) | undefined
  /** Its stream broke: it is followed again after a wait. */
  onError?: ((error: ApiError) => void) | undefined
  /** Its stream won't be followed again. */
  onEnd?: ((error: ApiError) => void) | undefined
}

/** An action's run: its following's options, and the signal that cancels it. */
export interface RunOptions extends FollowOptions {
  /** Gives up: the action is cancelled on the service, unless it has ended. */
  signal?: AbortSignal | undefined
}

/** The thrown error for an affordance the description lacks. */
function lacks(td: ThingDescription, what: string): Error {
  return new Error(`${td.title} has no ${what}`)
}

/** A Thing's own socket, and the names it tells, as the Thing's description gives them. */
interface Socket {
  readonly url: URL
  /** The observable properties whose changes it tells. */
  readonly properties: readonly string[]
  /** The events it tells. */
  readonly events: readonly string[]
}

/**
 * `td`'s own socket, if it gives one, its URL on `root`'s origin: the first an observable property
 * or an event gives, and the names whose forms give the same.
 */
function socketOf(td: ThingDescription, root: URL): Socket | undefined {
  let url: URL | undefined
  const on = (forms: readonly Form[] | undefined, op: string) => {
    const form = findSocketForm(forms, op)
    if (form === undefined) return false
    const at = socketUrl(form.href, root)
    url ??= at
    return at.href === url.href
  }
  const properties = Object.entries(td.properties ?? {})
    .filter(([, property]) => property.observable === true && on(property.forms, 'observeproperty'))
    .map(([name]) => name)
  const events = Object.entries(td.events ?? {})
    .filter(([, event]) => on(event.forms, 'subscribeevent'))
    .map(([name]) => name)
  return url === undefined ? undefined : { url, properties, events }
}

/** A Thing, used through its description `td`, by `client`. */
export class ConsumedThing {
  /** The Thing's name: its key in the service's list. */
  readonly name: string
  readonly td: ThingDescription
  readonly client: Client
  readonly #socket: Socket | undefined

  constructor(client: Client, name: string, td: ThingDescription) {
    this.client = client
    this.name = name
    this.td = td
    this.#socket = socketOf(td, client.root)
    markRaw(this)
  }

  /** The Thing's socket, if it tells any of its properties' changes. */
  get #changesSocket(): Socket | undefined {
    return this.#socket?.properties.length === 0 ? undefined : this.#socket
  }

  /** The Thing's socket, if it tells any of its events. */
  get #eventsSocket(): Socket | undefined {
    return this.#socket?.events.length === 0 ? undefined : this.#socket
  }

  /**
   * Whether `observeProperties` tells property `name`'s changes: it is observable, on the Thing's
   * socket where its description gives one, else on its stream of changes.
   */
  observes(name: string): boolean {
    const socket = this.#changesSocket
    if (socket !== undefined) return socket.properties.includes(name)
    return (
      this.td.properties?.[name]?.observable === true &&
      findForm(this.td.forms, 'observeallproperties', { sse: true }) !== undefined
    )
  }

  /**
   * Whether `subscribeEvents` tells any event: the Thing has events, and its socket tells them, or
   * where its description gives no socket, its stream of events.
   */
  get tellsEvents(): boolean {
    if (this.#eventsSocket !== undefined) return true
    return (
      Object.keys(this.td.events ?? {}).length > 0 &&
      findForm(this.td.forms, 'subscribeallevents', { sse: true }) !== undefined
    )
  }

  /** The URL of `forms`' form for `op`, or an error that says what is lacking. */
  #url(forms: readonly Form[] | undefined, op: string, what: string, sse = false): URL {
    const form = findForm(forms, op, { sse })
    if (form === undefined) throw lacks(this.td, `${op} form for ${what}`)
    return resolve(form.href, this.client.root)
  }

  #property(name: string, op: string, sse = false): URL {
    return this.#url(this.td.properties?.[name]?.forms, op, `property "${name}"`, sse)
  }

  /** Reads property `name`. */
  async readProperty<T = unknown>(name: string, options: RequestOptions = {}): Promise<T> {
    return (await this.client.request(this.#property(name, 'readproperty'), options)) as T
  }

  /** Writes `value`, any JSON value, to property `name`. */
  async writeProperty(name: string, value: unknown, options: RequestOptions = {}): Promise<void> {
    const url = this.#property(name, 'writeproperty')
    await this.client.request(url, { ...options, method: 'PUT', body: value })
  }

  /** Puts property `name` back to its default, as teta-wot's `{property}/reset` does. */
  async resetProperty(name: string, options: RequestOptions = {}): Promise<void> {
    const url = this.#property(name, 'writeproperty')
    url.pathname = `${url.pathname.replace(/\/+$/, '')}/reset`
    await this.client.request(url, { ...options, method: 'POST' })
  }

  /** Every property's value, by name. */
  async readAllProperties(options: RequestOptions = {}): Promise<Record<string, unknown>> {
    const url = this.#url(this.td.forms, 'readallproperties', 'its properties')
    return (await this.client.request(url, options)) as Record<string, unknown>
  }

  /** Writes several properties: none is written unless every value is valid. */
  async writeMultipleProperties(
    values: Readonly<Record<string, unknown>>,
    options: RequestOptions = {},
  ): Promise<void> {
    const url = this.#url(this.td.forms, 'writemultipleproperties', 'its properties')
    await this.client.request(url, { ...options, method: 'PUT', body: values })
  }

  /** The address of action `name`'s invocation `id`: its description's form's, else the API's. */
  invocationUrl(name: string, id: string): URL {
    // The form that cancels too: an action whose output is a blob has another, its download's.
    const forms = this.td.actions?.[name]?.forms ?? []
    const form = forms.find((f) => performs(f, 'queryaction') && performs(f, 'cancelaction'))
    return resolve(form?.href ?? 'action_invocations/{id}', this.client.root, { id })
  }

  /**
   * Starts action `name` with `input`, and returns its invocation, followed until it ends.
   * Without an input, an action whose input is an object is sent an empty one.
   */
  async invokeAction<Output = unknown>(
    name: string,
    input?: unknown,
    options: FollowOptions = {},
  ): Promise<Invocation<Output>> {
    const action = this.td.actions?.[name]
    const url = this.#url(action?.forms, 'invokeaction', `action "${name}"`)
    const body = input === undefined && action?.input?.type === 'object' ? {} : input
    const record = (await this.client.request(url, {
      method: 'POST',
      body,
      signal: options.signal,
    })) as InvocationRecord
    return new Invocation<Output>(this.client, record, this.invocationUrl(name, record.id), options)
  }

  /**
   * Runs action `name` with `input` to its end, and returns its output, or throws an
   * `ApiError`. When `signal` aborts first, the action is cancelled on the service, unless it
   * has ended, and the error is `aborted`.
   */
  async run<Output = unknown>(
    name: string,
    input?: unknown,
    options: RunOptions = {},
  ): Promise<Output> {
    const invocation = await this.invokeAction<Output>(name, input, options)
    return finish(invocation, options.signal)
  }

  /** Action `name`'s invocations that the service keeps, as lists show them. */
  async invocations(name: string, options: RequestOptions = {}): Promise<InvocationSummary[]> {
    const url = this.#url(this.td.actions?.[name]?.forms, 'invokeaction', `action "${name}"`)
    return (await this.client.request(url, options)) as InvocationSummary[]
  }

  /** Follows action `name`'s invocations that haven't ended, such as another page's. */
  async ongoing(name: string, options: FollowOptions = {}): Promise<Invocation[]> {
    const records = await this.invocations(name, options)
    return records
      .filter((record) => record.status === 'pending' || record.status === 'running')
      .map((summary) => {
        // A list leaves out the input, output and log, which the first poll reads.
        const record: InvocationRecord = { input: null, log: [], ...summary }
        return new Invocation(this.client, record, this.invocationUrl(name, record.id), options)
      })
  }

  /** Joins what `join` follows with `options`' parts, until it is left or `signal` aborts. */
  #joined(join: () => () => void, options: ObserveOptions): () => void {
    const leave = join()
    if (options.signal?.aborted === true) leave()
    options.signal?.addEventListener('abort', leave, { once: true })
    return () => {
      options.signal?.removeEventListener('abort', leave)
      leave()
    }
  }

  /**
   * Follows the shared stream at `url`, telling `onMessage` of each event, with `options`'
   * parts; returns the function that leaves.
   */
  #follow(url: URL, onMessage: (message: SseMessage) => void, options: ObserveOptions) {
    const listener: StreamListener = {
      message: onMessage,
      opened: () => options.onOpen?.(),
      broke: (error) => options.onError?.(error),
      ended: (error) => options.onEnd?.(error),
    }
    return this.#joined(() => this.client.listen(url, listener), options)
  }

  /**
   * Follows what `followed` names on the Thing's socket, telling `tell` of each, with `options`'
   * parts; returns the function that leaves.
   */
  #observe(
    socket: Socket,
    followed: Followed,
    tell: Pick<SocketListener, 'property' | 'event'>,
    options: ObserveOptions,
  ) {
    const listener: SocketListener = {
      ...tell,
      opened: () => options.onOpen?.(),
      broke: (error) => options.onError?.(error),
      ended: (error) => options.onEnd?.(error),
    }
    return this.#joined(() => this.client.observe(socket.url, followed, listener), options)
  }

  /** The Thing's shared stream of its observable properties' changes, if it has one. */
  get #allProperties(): URL | undefined {
    const form = findForm(this.td.forms, 'observeallproperties', { sse: true })
    return form === undefined ? undefined : resolve(form.href, this.client.root)
  }

  /**
   * Tells `onChange` the name and new value of each observable property that changes: each
   * that `observes`. teta-wot sends no first value: `onOpen` says when to read what may have been
   * missed.
   */
  observeProperties(
    onChange: (name: string, value: unknown) => void,
    options: ObserveOptions = {},
  ): () => void {
    const socket = this.#changesSocket
    if (socket !== undefined) {
      return this.#observe(
        socket,
        { properties: socket.properties },
        { property: onChange },
        options,
      )
    }
    const url = this.#allProperties
    if (url === undefined) throw lacks(this.td, 'observeallproperties form')
    return this.#follow(url, (message) => this.#told(message, onChange), options)
  }

  /** Tells `onValue` each new value of observable property `name`, as `observeProperties` does. */
  observeProperty(
    name: string,
    onValue: (value: unknown) => void,
    options: ObserveOptions = {},
  ): () => void {
    const socket = this.#socket
    if (socket?.properties.includes(name) === true) {
      const tell = { property: (_: string, value: unknown) => onValue(value) }
      return this.#observe(socket, { properties: [name] }, tell, options)
    }
    const own = this.#property(name, 'observeproperty', true)
    const shared = this.#allProperties
    if (shared === undefined) {
      return this.#follow(own, (message) => this.#told(message, (_, v) => onValue(v)), options)
    }
    return this.#follow(
      shared,
      (message) => this.#told(message, (changed, value) => changed === name && onValue(value)),
      options,
    )
  }

  /**
   * Tells `onEvent` the name and data of each of the Thing's events: on its socket, where its
   * description gives one, else on its shared stream of them, `subscribeallevents`.
   */
  subscribeEvents(
    onEvent: (name: string, data: unknown) => void,
    options: ObserveOptions = {},
  ): () => void {
    const socket = this.#eventsSocket
    if (socket !== undefined) {
      return this.#observe(socket, { events: socket.events }, { event: onEvent }, options)
    }
    const form = findForm(this.td.forms, 'subscribeallevents', { sse: true })
    if (form === undefined) throw lacks(this.td, 'subscribeallevents form')
    const url = resolve(form.href, this.client.root)
    return this.#follow(url, (message) => this.#told(message, onEvent), options)
  }

  /** Tells `onData` the data of each of event `name`'s occurrences, while it is followed. */
  subscribeEvent(
    name: string,
    onData: (data: unknown) => void,
    options: ObserveOptions = {},
  ): () => void {
    const socket = this.#socket
    if (socket?.events.includes(name) === true) {
      const tell = { event: (_: string, data: unknown) => onData(data) }
      return this.#observe(socket, { events: [name] }, tell, options)
    }
    const own = this.#url(this.td.events?.[name]?.forms, 'subscribeevent', `event "${name}"`, true)
    const form = findForm(this.td.forms, 'subscribeallevents', { sse: true })
    if (form === undefined) {
      return this.#follow(own, (message) => this.#told(message, (_, data) => onData(data)), options)
    }
    return this.#follow(
      resolve(form.href, this.client.root),
      (message) => this.#told(message, (event, data) => event === name && onData(data)),
      options,
    )
  }

  /** An event's JSON read, told by its name; one that can't be read is let go. */
  #told(message: SseMessage, tell: (name: string, value: unknown) => void): void {
    let value: unknown
    try {
      value = JSON.parse(message.data)
    } catch {
      return
    }
    tell(message.event, value)
  }

  /** The URL of the Thing's MJPEG stream `name`, from its description's links. */
  streamUrl(name: string): URL {
    const link = findLink(this.td, MJPEG, name)
    if (link === undefined) throw lacks(this.td, `stream "${name}"`)
    return resolve(link.href, this.client.root)
  }

  /** The Thing's binary stream `name`'s link, which its parameters' schema is in. */
  binaryLink(name: string): Link {
    const link = findLink(this.td, BINARY, name, { subprotocol: 'websocket' })
    if (link === undefined) throw lacks(this.td, `binary stream "${name}"`)
    return link
  }

  /** The URL of the Thing's binary stream `name`: a WebSocket's, `ws:` or `wss:`. */
  binaryUrl(name: string): URL {
    const url = resolve(this.binaryLink(name).href, this.client.root)
    if (url.protocol === 'http:') url.protocol = 'ws:'
    else if (url.protocol === 'https:') url.protocol = 'wss:'
    return url
  }

  /** Whether the description has property `name`. */
  hasProperty(name: string): boolean {
    return this.td.properties?.[name] !== undefined
  }

  /** Whether the description has action `name`. */
  hasAction(name: string): boolean {
    return this.td.actions?.[name] !== undefined
  }
}

/** The Thing `name` described by `td`, used by `client`. */
export function consume(client: Client, name: string, td: ThingDescription): ConsumedThing {
  return new ConsumedThing(client, name, td)
}
