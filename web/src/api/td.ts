/**
 * The parts of a W3C Thing Description (TD 1.1) the app reads, as teta-wot writes them
 * (ADR-0022). The OpenAPI document types a description as an empty object, so its shape is
 * written here by hand; the end-to-end tests hold it to the service's.
 *
 * Every URL the client uses comes from a description's forms and links, resolved against the
 * client's own root, never against the description's `base`: teta-wot writes `base` from the
 * request's `Host`, which is Vite's in development. A Thing's own WebSocket, `{thing}/ws`, is a
 * form of each of its observable properties and each of its events, its URL whole, its host
 * the request's too: only its path is taken, on the root's origin.
 */

/** Where and how to perform an operation on an affordance. */
export interface Form {
  /** A path, such as `/api/v1/stage/position`, or a URL. */
  readonly href: string
  /** The operations this form performs, such as `readproperty`. */
  readonly op?: string | readonly string[]
  readonly contentType?: string
  /** `sse` for server-sent events. */
  readonly subprotocol?: string
  readonly [member: string]: unknown
}

/** A JSON Schema-like description of a value. Keywords the app doesn't read pass through. */
export interface DataSchema {
  readonly type?: 'boolean' | 'integer' | 'number' | 'string' | 'object' | 'array' | 'null'
  readonly title?: string
  readonly description?: string
  readonly unit?: string
  readonly readOnly?: boolean
  readonly writeOnly?: boolean
  readonly default?: unknown
  readonly enum?: readonly unknown[]
  readonly minimum?: number
  readonly maximum?: number
  readonly properties?: Readonly<Record<string, DataSchema>>
  readonly items?: DataSchema
  readonly required?: readonly string[]
  readonly [keyword: string]: unknown
}

/** A property: its value's schema, whether it is observable, and its forms. */
export interface PropertyAffordance extends DataSchema {
  readonly observable?: boolean
  readonly forms: readonly Form[]
}

/** An action: its input's and output's schemas, and its forms. */
export interface ActionAffordance {
  readonly title?: string
  readonly description?: string
  readonly input?: DataSchema
  readonly output?: DataSchema
  readonly safe?: boolean
  readonly idempotent?: boolean
  readonly synchronous?: boolean
  /** The variables of its forms' templates: `id`, in its invocations' form. */
  readonly uriVariables?: Readonly<Record<string, DataSchema>>
  readonly forms: readonly Form[]
}

/** An event: its data's schema, and its forms. */
export interface EventAffordance {
  readonly title?: string
  readonly description?: string
  readonly data?: DataSchema
  readonly forms: readonly Form[]
}

/** A link to another of the Thing's resources: an MJPEG stream, its viewer, a binary stream. */
export interface Link {
  readonly href: string
  /** Its media type, such as `multipart/x-mixed-replace`. */
  readonly type?: string
  readonly rel?: string
  /** `websocket`, for a binary stream. */
  readonly subprotocol?: string
  /** A binary stream's parameters' schema. */
  readonly parameters?: DataSchema
  readonly [member: string]: unknown
}

/** A security scheme, as a description defines it: `bearer` for the service's token (ADR-0033). */
export interface SecurityScheme {
  /** `bearer`, `basic` or `nosec`. */
  readonly scheme: string
  /** Where the credentials go: `header`, in the header `name`, `Authorization`. */
  readonly in?: string
  readonly name?: string
  readonly description?: string
  readonly [member: string]: unknown
}

/** A Thing's description. */
export interface ThingDescription {
  readonly id?: string
  readonly title: string
  readonly description?: string
  /** The URL teta-wot resolves its own paths against: never read here (see above). */
  readonly base?: string
  /**
   * The schemes every interaction needs, by name: `bearer_sc` when the service asks for its
   * token, `no_security` when it doesn't (ADR-0033).
   */
  readonly security?: string | readonly string[]
  /** The schemes `security` names, by name. */
  readonly securityDefinitions?: Readonly<Record<string, SecurityScheme>>
  readonly properties?: Readonly<Record<string, PropertyAffordance>>
  readonly actions?: Readonly<Record<string, ActionAffordance>>
  readonly events?: Readonly<Record<string, EventAffordance>>
  /** The forms for the whole Thing, such as `observeallproperties`. */
  readonly forms?: readonly Form[]
  readonly links?: readonly Link[]
  readonly [member: string]: unknown
}

/** The media type of an MJPEG stream's link. */
export const MJPEG = 'multipart/x-mixed-replace'

/** The media type of a binary stream's link. */
export const BINARY = 'application/octet-stream'

/** Whether `href` is a WebSocket's. */
function isWebSocket(href: string): boolean {
  return /^wss?:/i.test(href)
}

/** Whether `form` performs `op`. */
export function performs(form: Form, op: string): boolean {
  return [form.op ?? []].flat().includes(op)
}

/**
 * The first form that performs `op` over HTTP: with `sse`, only a form of server-sent events
 * counts, and without it, none does. A WebSocket's form never counts.
 */
export function findForm(
  forms: readonly Form[] | undefined,
  op: string,
  { sse = false }: { sse?: boolean } = {},
): Form | undefined {
  return forms?.find(
    (form) => performs(form, op) && (form.subprotocol === 'sse') === sse && !isWebSocket(form.href),
  )
}

/**
 * The first form that performs `op` over a WebSocket: the Thing's own socket's, at
 * `ws://…/{thing}/ws`, which teta-wot gives each observable property, for `observeproperty`,
 * and each event, for `subscribeevent`.
 */
export function findSocketForm(forms: readonly Form[] | undefined, op: string): Form | undefined {
  return forms?.find((form) => performs(form, op) && isWebSocket(form.href))
}

/**
 * The URL of a Thing's socket whose form says `href`: its path, and any query, on `root`'s
 * origin, `ws:` for `http:` and `wss:` for `https:`. The host teta-wot writes is the one it was
 * asked under, as for `base`, so it is never followed.
 */
export function socketUrl(href: string, root: URL): URL {
  const given = new URL(href, root)
  const url = new URL(`${given.pathname}${given.search}`, root)
  url.protocol = url.protocol === 'https:' ? 'wss:' : 'ws:'
  return url
}

/**
 * `href` with each of its template's `{name}` replaced by `variables[name]`, encoded: as
 * `/api/v1/action_invocations/{id}`. A name without a value is left as it is.
 */
export function expand(href: string, variables: Readonly<Record<string, string>> = {}): string {
  return href.replace(/\{([^{}]+)\}/g, (whole, name: string) => {
    const value = variables[name]
    return value === undefined ? whole : encodeURIComponent(value)
  })
}

/** The URL of `href`, its template expanded, resolved against `root`. */
export function resolve(
  href: string,
  root: URL,
  variables?: Readonly<Record<string, string>>,
): URL {
  return new URL(expand(href, variables), root)
}

/** `type` without its parameters, in lower case: `multipart/x-mixed-replace`. */
export function mediaType(type: string | null | undefined): string {
  return (type ?? '').split(';')[0]!.trim().toLowerCase()
}

/** The last part of `href`'s path: a link's name, as `preview` for `/api/v1/camera/preview`. */
export function lastSegment(href: string): string {
  const path = href.split(/[?#]/)[0]!.replace(/\/+$/, '')
  return decodeURIComponent(path.slice(path.lastIndexOf('/') + 1))
}

/** The Thing's link of media type `type` named `name`, if it has one. */
export function findLink(
  td: ThingDescription,
  type: string,
  name: string,
  { subprotocol }: { subprotocol?: string } = {},
): Link | undefined {
  return td.links?.find(
    (link) =>
      mediaType(link.type) === type &&
      (subprotocol === undefined || link.subprotocol === subprotocol) &&
      lastSegment(link.href) === name,
  )
}

/** The names of the Thing's links of media type `type`. */
export function linkNames(td: ThingDescription, type: string): string[] {
  return (td.links ?? [])
    .filter((link) => mediaType(link.type) === type)
    .map((link) => lastSegment(link.href))
}
