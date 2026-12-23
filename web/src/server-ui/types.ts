/**
 * Panels as the service serves them (ADR-0011): `tetera-ui-api`'s `Panel`, as its schema,
 * `crates/tetera-ui-api/schema/panel.schema.json`, has it. A panel's schema refers to itself, so
 * the Thing Descriptions and the OpenAPI document type a served panel only as an object (P1.09's
 * `ServedPanel`): these types are written from the schema instead, and `schema.test.ts` holds
 * them to it, kind by kind and field by field. Each field the renderers read is named in
 * `FIELDS`, which that test compares with the schema.
 *
 * Ported from microscope's `web/src/server-ui/types.ts`, for `tetera-ui-api`'s elements.
 */

/** A property, by name: of the panel's own Thing, unless another is named. */
export interface Binding {
  /** The Thing whose property it is, such as `camera`: the panel's own, unless named. */
  readonly thing?: string | null
  /** The property's name, such as `exposure_ms`. */
  readonly property: string
}

/**
 * When an element shows: a test of properties' values, made again each time one of them
 * changes. A property whose value isn't known yet reads as `null`; numbers compare by value.
 */
export type Condition =
  | { readonly equals: Binding & { readonly value: unknown } }
  | { readonly one_of: Binding & { readonly values: readonly unknown[] } }
  | { readonly all: readonly Condition[] }
  | { readonly any: readonly Condition[] }
  | { readonly not: Condition }

/** A run of text, and how it is shown. */
export interface Span {
  readonly text: string
  readonly bold?: boolean
  readonly italic?: boolean
  /** A link, opened outside the app: only an `http` or `https` URL with a host. */
  readonly href?: string | null
}

/** Text with a little emphasis, and links: spans, never markup. */
export type RichText = readonly Span[]

/** What every element may have: the condition under which it shows. */
interface Shown {
  readonly when?: Condition | null
}

/** What every input shares: its property, its label, its help, and how it is written. */
export interface Field extends Binding {
  readonly label: string
  /** A sentence of help, shown with it. */
  readonly help?: string | null
  /** Read the property again this many ms after writing it. */
  readonly read_back_ms?: number | null
  /** Its Thing lacks the property: it is drawn as broken. */
  readonly broken?: boolean
}

/** Elements together, in a column or a row, perhaps titled and folding. */
export interface GroupElement extends Shown {
  readonly kind: 'group'
  readonly title?: string | null
  readonly layout?: 'column' | 'row'
  readonly fold?: 'fixed' | 'open' | 'closed'
  readonly elements: readonly Element[]
}

/** A number with a unit, limits and a step. */
export interface NumberElement extends Shown, Field {
  readonly kind: 'number'
  readonly unit?: string | null
  readonly min?: number | null
  readonly max?: number | null
  readonly step?: number | null
  /** `duration_hms`: a number of seconds, entered as hours, minutes and seconds. */
  readonly input?: 'default' | 'duration_hms'
}

/** A whole number. */
export interface IntegerElement extends Shown, Field {
  readonly kind: 'integer'
  readonly unit?: string | null
  readonly min?: number | null
  readonly max?: number | null
  readonly step?: number | null
}

/** Text entered. */
export interface TextElement extends Shown, Field {
  readonly kind: 'text'
  readonly max_length?: number | null
  readonly multiline?: boolean
}

/** On or off. */
export interface ToggleElement extends Shown, Field {
  readonly kind: 'toggle'
}

/** A value to choose, and its label. */
export interface Choice {
  readonly label: string
  readonly value: unknown
}

/** One of a list. */
export interface SelectElement extends Shown, Field {
  readonly kind: 'select'
  readonly options: readonly Choice[]
}

/** A number between two limits, dragged. */
export interface SliderElement extends Shown, Field {
  readonly kind: 'slider'
  readonly unit?: string | null
  readonly min: number
  readonly max: number
  /** Continuous, unless set. */
  readonly step?: number | null
}

/** What a button says when its action succeeds: this message, or the action's output. */
export type Success = { readonly message: string } | 'output'

/** A button that invokes an action by name, with its input. */
export interface ButtonElement extends Shown {
  readonly kind: 'button'
  /** The Thing whose action it is: the panel's own, unless named. */
  readonly thing?: string | null
  readonly action: string
  readonly label: string
  /** The action's input: `{}` unless given. */
  readonly input?: unknown
  /** A question to answer before it runs. */
  readonly confirm?: string | null
  readonly progress?: 'inline' | 'dialog'
  /** The camera whose small live stream its progress dialog shows. */
  readonly stream?: string | null
  /** Whether it can be cancelled while it runs: yes, unless false. */
  readonly cancellable?: boolean
  readonly success?: Success | null
  /** Whether the panel is described again once it succeeds. */
  readonly refresh?: boolean
  readonly secondary?: boolean
  /** Its Thing lacks the action: it is drawn as broken. */
  readonly broken?: boolean
}

/** How far something has come: its property's value out of `max`, 1 unless set. */
export interface ProgressElement extends Shown, Binding {
  readonly kind: 'progress'
  readonly label: string
  readonly max?: number | null
  readonly broken?: boolean
}

/** A property's value, read only. */
export interface ValueElement extends Shown, Binding {
  readonly kind: 'value'
  readonly label: string
  readonly unit?: string | null
  /** How many decimal places a number shows: as it comes, unless set. */
  readonly decimals?: number | null
  readonly help?: string | null
  readonly broken?: boolean
}

/** A paragraph of help, with bullets after it. */
export interface HelpElement extends Shown {
  readonly kind: 'help'
  readonly text: RichText
  readonly bullets?: readonly RichText[]
}

/** A camera's small live stream. */
export interface StreamElement extends Shown {
  readonly kind: 'stream'
  /** The camera's Thing: `camera`, unless named. */
  readonly camera?: string | null
  /** What it shows, in words, for those who can't see it. */
  readonly label?: string | null
}

/** An element of a kind this app knows. */
export type KnownElement =
  | GroupElement
  | NumberElement
  | IntegerElement
  | TextElement
  | ToggleElement
  | SelectElement
  | SliderElement
  | ButtonElement
  | ProgressElement
  | ValueElement
  | HelpElement
  | StreamElement

/** An element of a kind a newer service may send: the app draws it as a short note. */
export interface UnknownElement extends Shown {
  readonly kind: string
  readonly [field: string]: unknown
}

/** One element of a panel. */
export type Element = KnownElement | UnknownElement

/** A panel: its elements, from the top. */
export interface Panel {
  readonly elements: readonly Element[]
}

/** The kinds this app draws. */
export type Kind = KnownElement['kind']

/**
 * The fields of each kind that the renderers read, beside `kind` and `when`: `schema.test.ts`
 * holds them to the schema's, so a field the server adds fails it until the app reads it.
 */
export const FIELDS: { readonly [K in Kind]: readonly string[] } = {
  group: ['title', 'layout', 'fold', 'elements'],
  number: [
    ...['thing', 'property', 'label', 'help', 'read_back_ms', 'broken'],
    ...['unit', 'min', 'max', 'step', 'input'],
  ],
  integer: [
    ...['thing', 'property', 'label', 'help', 'read_back_ms', 'broken'],
    ...['unit', 'min', 'max', 'step'],
  ],
  text: [
    ...['thing', 'property', 'label', 'help', 'read_back_ms', 'broken'],
    ...['max_length', 'multiline'],
  ],
  toggle: ['thing', 'property', 'label', 'help', 'read_back_ms', 'broken'],
  select: ['thing', 'property', 'label', 'help', 'read_back_ms', 'broken', 'options'],
  slider: [
    ...['thing', 'property', 'label', 'help', 'read_back_ms', 'broken'],
    ...['unit', 'min', 'max', 'step'],
  ],
  button: [
    ...['thing', 'action', 'label', 'input', 'confirm', 'progress', 'stream', 'cancellable'],
    ...['success', 'refresh', 'secondary', 'broken'],
  ],
  progress: ['thing', 'property', 'label', 'max', 'broken'],
  value: ['thing', 'property', 'label', 'unit', 'decimals', 'help', 'broken'],
  help: ['text', 'bullets'],
  stream: ['camera', 'label'],
}

/** The kinds this app draws, in the schema's order. */
export const KINDS = Object.keys(FIELDS) as Kind[]

/** Whether `element` is of a kind this app draws. */
export function isKnown(element: Element): element is KnownElement {
  return (KINDS as readonly string[]).includes(element.kind)
}

/** The panel's own Thing when an element names none. */
export function thingOf(named: string | null | undefined, own: string): string {
  return named === undefined || named === null || named === '' ? own : named
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

/**
 * `value` read as a panel, as a Thing serves it: an object with its `elements`, each an object
 * with a `kind`. What isn't is left out of the elements it is in, and anything else is no
 * panel. The server checked the panel (ADR-0011); this keeps a renderer from meeting what it
 * can't draw at all.
 */
export function readPanel(value: unknown): Panel | undefined {
  if (!isRecord(value) || !Array.isArray(value.elements)) return undefined
  return { elements: readElements(value.elements) }
}

function readElements(elements: readonly unknown[]): Element[] {
  return elements.filter(isRecord).flatMap((element): Element[] => {
    const { kind } = element
    if (typeof kind !== 'string') return []
    if (kind !== 'group') return [{ ...element, kind }]
    const inner = Array.isArray(element.elements) ? readElements(element.elements) : []
    return [{ ...element, kind, elements: inner } as GroupElement]
  })
}

/** The property a Thing serves its panel as (P1.09). */
export const SETTINGS_UI = 'settings_ui'

/**
 * A key for `element`, the `n`th of its list, that changes when the element does, so that its
 * view is drawn afresh. A group's is what it is itself: a change within it is its elements' to
 * make, and a fold the reader opened stays open.
 */
export function keyOf(element: Element, n: number): string {
  if (element.kind !== 'group') return `${n}:${JSON.stringify(element)}`
  const { title, layout, fold, when } = element as GroupElement
  return `${n}:group:${JSON.stringify([title, layout, fold, when])}`
}
