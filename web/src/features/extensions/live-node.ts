/**
 * The live view's node (P2.17): one node the preview runs on every frame of every stream's
 * session (P2.24), chosen from those it can run. `live_nodes` lists them, each with its
 * parameters' JSON Schema and the extension that registered it. A choice is written to
 * `live_node` as `{node, parameters}`, and cleared by resetting it, as teta-wot refuses a `null`
 * body. A choice the preview refuses is a 422, its message naming each problem by its
 * parameter's place: ``recipe `preview` has 2 problems: node `live`, parameters at `/x`: …; …``.
 * A node that fails as it runs is taken out, and `live_node_error`, observed, says why.
 *
 * The parameters are a form when their schema is an object's whose properties are each a plain
 * value: an integer, a number, a boolean, a string, or one of a few. Any other is written as
 * JSON. Pure, so it is tested without a page.
 */
import { ApiError, type ValueOf } from '../../api'

/** The preview's Thing, whose live view runs the node. */
export const PREVIEW = 'preview'

/** A choice of the live view's node, as `live_node` holds it. */
export type LiveNode = NonNullable<ValueOf<'preview', 'live_node'>>

/** Why the live view's node was taken out, as `live_node_error` says. */
export type LiveNodeError = NonNullable<ValueOf<'preview', 'live_node_error'>>

/** A node the live view can run, as `live_nodes` offers it. */
export type Offered = ValueOf<'preview', 'live_nodes'>[number]

/** A value one of a few may take. */
export type Plain = string | number | boolean | null

/** What every parameter of a form has. */
interface Named {
  /** Its name in the parameters. */
  readonly name: string
  /** Its label: its schema's title, or its name. */
  readonly label: string
  /** What its schema says of it. */
  readonly hint: string | undefined
  /** Whether the node needs it. */
  readonly required: boolean
}

/** A parameter of a node, as its form draws it. */
export type Parameter =
  | (Named & {
      readonly kind: 'number'
      readonly whole: boolean
      readonly min: number | undefined
      readonly max: number | undefined
      readonly initial: number | undefined
    })
  | (Named & { readonly kind: 'boolean'; readonly initial: boolean | undefined })
  | (Named & { readonly kind: 'text'; readonly initial: string | undefined })
  | (Named & {
      readonly kind: 'choice'
      readonly options: readonly Plain[]
      readonly initial: Plain | undefined
    })

/** What a form holds of each parameter: a number, NaN for none; a switch; text; or a choice. */
export type Values = Record<string, number | boolean | string>

/** Whether `value` is a JSON object. */
function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

/** Whether `value` is one of a few's. */
function isPlain(value: unknown): value is Plain {
  return (
    value === null ||
    typeof value === 'string' ||
    typeof value === 'number' ||
    typeof value === 'boolean'
  )
}

/** What would make a schema more than a plain object's, at its top. */
const COMPOSED = ['$ref', 'oneOf', 'anyOf', 'allOf', 'not', 'if', 'patternProperties'] as const

/** `type`, one type or a list, as its one type other than null, and whether null is one. */
function typeOf(type: unknown): { type: string | undefined; nullable: boolean } {
  if (typeof type === 'string') return { type, nullable: false }
  if (!Array.isArray(type)) return { type: undefined, nullable: false }
  const others = type.filter((t) => t !== 'null')
  return {
    type: others.length === 1 && typeof others[0] === 'string' ? others[0] : undefined,
    nullable: others.length < type.length,
  }
}

/** A name as a label: its first letter in capitals, `_` as spaces, `x` as `X`. */
function labelOf(name: string): string {
  const spaced = name.replaceAll('_', ' ')
  return spaced.charAt(0).toUpperCase() + spaced.slice(1)
}

/** A number of `schema`'s, `key`, if it has one. */
function numberAt(schema: Record<string, unknown>, key: string): number | undefined {
  const value = schema[key]
  return typeof value === 'number' && Number.isFinite(value) ? value : undefined
}

/** The parameter `name` of the property schema `schema`, or none if a form can't draw it. */
function parameterOf(name: string, schema: unknown, required: boolean): Parameter | undefined {
  if (!isRecord(schema) || COMPOSED.some((key) => key in schema)) return undefined
  const { type, nullable } = typeOf(schema.type)
  const named = {
    name,
    label: typeof schema.title === 'string' && schema.title !== '' ? schema.title : labelOf(name),
    hint: typeof schema.description === 'string' ? schema.description : undefined,
    required: required && !nullable,
  }
  const initial = schema.default
  const choices = 'const' in schema ? [schema.const] : schema.enum
  if (Array.isArray(choices)) {
    if (choices.length === 0 || !choices.every(isPlain)) return undefined
    return {
      ...named,
      kind: 'choice',
      options: choices,
      initial: isPlain(initial) && choices.includes(initial) ? initial : undefined,
    }
  }
  if (type === 'integer' || type === 'number') {
    return {
      ...named,
      kind: 'number',
      whole: type === 'integer',
      min: numberAt(schema, 'minimum'),
      max: numberAt(schema, 'maximum'),
      initial: typeof initial === 'number' ? initial : undefined,
    }
  }
  if (type === 'boolean') {
    return {
      ...named,
      kind: 'boolean',
      initial: typeof initial === 'boolean' ? initial : undefined,
    }
  }
  if (type === 'string' && !('format' in schema && schema.format === 'binary')) {
    return { ...named, kind: 'text', initial: typeof initial === 'string' ? initial : undefined }
  }
  return undefined
}

/**
 * `schema` as a form: its parameters, in its order, or none if it isn't a plain object's. A node
 * that takes no parameters has a form of none.
 */
export function formOf(schema: unknown): Parameter[] | undefined {
  if (schema === true || (isRecord(schema) && Object.keys(schema).length === 0)) return []
  if (!isRecord(schema) || COMPOSED.some((key) => key in schema)) return undefined
  if (schema.type !== undefined && schema.type !== 'object') return undefined
  const properties = schema.properties ?? {}
  if (!isRecord(properties)) return undefined
  const required = Array.isArray(schema.required) ? schema.required : []
  const form: Parameter[] = []
  for (const [name, property] of Object.entries(properties)) {
    const parameter = parameterOf(name, property, required.includes(name))
    if (parameter === undefined) return undefined
    form.push(parameter)
  }
  return form
}

/** What a choice holds of `value`: its JSON, as a select's value is text. */
export const choiceKey = (value: Plain): string => JSON.stringify(value)

/**
 * What `form` holds before anything is typed: each parameter as `given` has it, if it is of its
 * kind; else its default; else none, off, empty or the first choice.
 */
export function startingValues(
  form: readonly Parameter[],
  given: Readonly<Record<string, unknown>> = {},
): Values {
  const values: Values = {}
  for (const parameter of form) {
    const was = given[parameter.name]
    switch (parameter.kind) {
      case 'number':
        values[parameter.name] = typeof was === 'number' ? was : (parameter.initial ?? NaN)
        break
      case 'boolean':
        values[parameter.name] = typeof was === 'boolean' ? was : (parameter.initial ?? false)
        break
      case 'text':
        values[parameter.name] = typeof was === 'string' ? was : (parameter.initial ?? '')
        break
      case 'choice': {
        const chosen =
          isPlain(was) && parameter.options.includes(was)
            ? was
            : (parameter.initial ?? parameter.options[0]!)
        values[parameter.name] = choiceKey(chosen)
        break
      }
    }
  }
  return values
}

/**
 * The parameters `values` give, as the node takes them: a number given, a switch, a choice, and
 * text, all but an optional one left empty. A number not given is left out, for the preview to
 * say if it needs it.
 */
export function parametersOf(
  form: readonly Parameter[],
  values: Readonly<Values>,
): Record<string, unknown> {
  const parameters: Record<string, unknown> = {}
  for (const parameter of form) {
    const value = values[parameter.name]
    switch (parameter.kind) {
      case 'number':
        if (typeof value === 'number' && !Number.isNaN(value)) parameters[parameter.name] = value
        break
      case 'boolean':
        parameters[parameter.name] = value === true
        break
      case 'text':
        if (typeof value === 'string' && (value !== '' || parameter.required)) {
          parameters[parameter.name] = value
        }
        break
      case 'choice': {
        const chosen = parameter.options.find((option) => choiceKey(option) === value)
        if (chosen !== undefined) parameters[parameter.name] = chosen
        break
      }
    }
  }
  return parameters
}

/** Parameters written as JSON, read: an object, or why they aren't. */
export function parametersFrom(
  text: string,
): { readonly parameters: Record<string, unknown> } | { readonly why: string } {
  if (text.trim() === '') return { parameters: {} }
  let read: unknown
  try {
    read = JSON.parse(text)
  } catch (error) {
    return { why: `This isn’t JSON: ${error instanceof Error ? error.message : String(error)}` }
  }
  return isRecord(read) ? { parameters: read } : { why: 'The parameters are an object, as `{}`' }
}

/** `parameters` in words: `x 0, y 0, width 640, height 480`; none for none. */
export function parametersSaid(parameters: Readonly<Record<string, unknown>>): string {
  return Object.entries(parameters)
    .map(([name, value]) => `${name} ${typeof value === 'string' ? value : JSON.stringify(value)}`)
    .join(', ')
}

/** A problem with a choice: the parameter it is at, if one, and what it is. */
export interface Problem {
  readonly parameter: string | undefined
  readonly words: string
}

/** The prefix of the preview's list of problems with its recipe. */
const LISTED = /^recipe `[^`]*` has \d+ problems?: ([\s\S]*)$/

/**
 * A problem with the live step's parameters, as the recipe's check says it: at a JSON pointer,
 * `` node `live`, parameters at `/x`: … ``, or with them all, `` node `live`, parameters: … ``.
 */
const AT = /^node `[^`]*`, parameters(?: at `([^`]*)`)?: ([\s\S]*)$/

/** A problem with the live step itself, `` node `live`: … ``, or with one of its inputs. */
const NODE = /^node `[^`]*`(?:, input `[^`]*`)?: ([\s\S]*)$/

/** A JSON pointer's first step, unescaped: the parameter it is in. */
function firstStep(pointer: string): string {
  const step = pointer.replace(/^\//, '').split('/')[0] ?? ''
  return step.replaceAll('~1', '/').replaceAll('~0', '~')
}

/** Each problem `message` names, as the preview lists them. */
function problemsIn(message: string): Problem[] {
  const listed = LISTED.exec(message)
  const each = listed === null ? [message] : listed[1]!.split(/; (?=node `)/)
  return each.map((one): Problem => {
    const at = AT.exec(one)
    if (at !== null) {
      const step = firstStep(at[1] ?? '')
      return { parameter: step === '' ? undefined : step, words: at[2]! }
    }
    return { parameter: undefined, words: NODE.exec(one)?.[1] ?? one }
  })
}

/**
 * Each problem the preview found with a choice, from its refusal `error`, a 422's: by the
 * parameter it is at, or none for the whole choice. None for another error.
 */
export function problemsOf(error: unknown): Problem[] {
  if (!(error instanceof ApiError) || error.kind !== 'invalid') return []
  const messages = error.fields.length > 0 ? error.fields.map((f) => f.message) : [error.message]
  return messages.filter((message) => message !== '').flatMap(problemsIn)
}
