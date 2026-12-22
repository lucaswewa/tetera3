/**
 * Typed facades over the Things (ADR-0022), after microscope's (its ADR-0021): the names of a
 * Thing's properties, actions and events, and their types, all come from the schemas generated
 * from the service's OpenAPI document, so that code using them fails to build when the service
 * changes under it.
 *
 * teta-wot names a property's schema `{thing}_{name}_value`, an action's `{thing}_{name}_input`
 * and `{thing}_{name}_output`, and an event's `{thing}_{name}_data`. A name read from them alone
 * could be another Thing's: `camera_stage_mapping_x_value` reads as `camera`'s `stage_mapping_x`.
 * So a name counts only where the document has its path, `…/{thing}/{name}`.
 *
 * Everything here is generic over the document, `Api`, so the tests hold the types to a fixture's.
 */
import { markRaw } from 'vue'
import type { API_ROOT, RequestOptions } from './client'
import type { components, paths } from './generated/schema'
import type { FollowOptions, Invocation } from './invocation'
import type { ConsumedThing, ObserveOptions, RunOptions } from './thing'

/** An API's document, as openapi-typescript writes it: its schemas and its paths. */
export interface Api {
  readonly schemas: object
  readonly paths: object
}

/** The service's document, as `npm run gen` makes it. */
export interface Generated {
  readonly schemas: components['schemas']
  readonly paths: paths
}

/** The paths of `A` that end in `/{thing}/{name}`. */
type PathOf<A extends Api, T extends string, N extends string> = Extract<
  keyof A['paths'],
  `${string}/${T}/${N}`
>

/** The names `N` with a schema `{T}_{N}_{Kind}` and a path `…/{T}/{N}`. */
type Named<
  A extends Api,
  T extends string,
  Kind extends string,
> = keyof A['schemas'] extends infer K
  ? K extends `${T}_${infer N}_${Kind}`
    ? [PathOf<A, T, N>] extends [never]
      ? never
      : N
    : never
  : never

/** The schema named `Name`. */
type Schema<A extends Api, Name extends string> = Name extends keyof A['schemas']
  ? A['schemas'][Name]
  : never

/** The Things' names kept for teta-wot's own routes. */
type Reserved =
  'things' | 'thing_descriptions' | 'action_invocations' | 'blob' | 'docs' | 'redoc' | 'directory'

/** The Thing whose description is at `K`, `{root}/{thing}/`. */
type ThingAt<K> = K extends `${typeof API_ROOT}${infer T}/`
  ? T
  : K extends `/${infer T}/`
    ? T
    : never

/** The Things of `A`: each path that is a description's. */
export type ThingName<A extends Api = Generated> = Exclude<
  ThingAt<keyof A['paths']> extends infer T ? (T extends `${string}/${string}` ? never : T) : never,
  Reserved
>

/** Thing `T`'s properties. */
export type PropertyName<T extends string, A extends Api = Generated> = Named<A, T, 'value'>

/** Property `P`'s value. */
export type ValueOf<T extends string, P extends string, A extends Api = Generated> = Schema<
  A,
  `${T}_${P}_value`
>

/** Thing `T`'s properties that can be written: those the document has a PUT for. */
export type WritableName<T extends string, A extends Api = Generated> = {
  [P in PropertyName<T, A>]: A['paths'][PathOf<A, T, P>] extends { put: object } ? P : never
}[PropertyName<T, A>]

/** Thing `T`'s properties that can be put back to their default. */
export type ResettableName<T extends string, A extends Api = Generated> = {
  [P in PropertyName<T, A>]: [PathOf<A, T, `${P}/reset`>] extends [never] ? never : P
}[PropertyName<T, A>]

/** Thing `T`'s actions. */
export type ActionName<T extends string, A extends Api = Generated> = Named<A, T, 'input'>

/** Action `N`'s input. */
export type InputOf<T extends string, N extends string, A extends Api = Generated> = Schema<
  A,
  `${T}_${N}_input`
>

/** Action `N`'s output. */
export type OutputOf<T extends string, N extends string, A extends Api = Generated> = Schema<
  A,
  `${T}_${N}_output`
>

/** Thing `T`'s events that have data. */
export type EventName<T extends string, A extends Api = Generated> = Named<A, T, 'data'>

/** Event `E`'s data. */
export type DataOf<T extends string, E extends string, A extends Api = Generated> = Schema<
  A,
  `${T}_${E}_data`
>

/** An input, which may be left out where nothing in it is required, then the options. */
type InputThen<Input, Options> = [null] extends [Input]
  ? [input?: Input, options?: Options]
  : Record<string, never> extends Input
    ? [input?: Input, options?: Options]
    : [input: Input, options?: Options]

/** Thing `T`, used through its affordances' generated types, such as `TypedThing<'stage'>`. */
export class TypedThing<T extends string, A extends Api = Generated> {
  /** The Thing, untyped: for what the document can't type, such as an event without data. */
  readonly thing: ConsumedThing

  constructor(thing: ConsumedThing) {
    this.thing = thing
    markRaw(this)
  }

  /** Reads property `name`. */
  read<P extends PropertyName<T, A>>(name: P, options?: RequestOptions): Promise<ValueOf<T, P, A>> {
    return this.thing.readProperty<ValueOf<T, P, A>>(name, options)
  }

  /** Writes property `name`, which can be written. */
  write<P extends WritableName<T, A>>(
    name: P,
    value: ValueOf<T, P, A>,
    options?: RequestOptions,
  ): Promise<void> {
    return this.thing.writeProperty(name, value, options)
  }

  /** Puts property `name` back to its default. */
  reset<P extends ResettableName<T, A>>(name: P, options?: RequestOptions): Promise<void> {
    return this.thing.resetProperty(name, options)
  }

  /** Tells `onValue` each new value of observable property `name`. */
  observe<P extends PropertyName<T, A>>(
    name: P,
    onValue: (value: ValueOf<T, P, A>) => void,
    options?: ObserveOptions,
  ): () => void {
    return this.thing.observeProperty(name, (value) => onValue(value as ValueOf<T, P, A>), options)
  }

  /** Starts action `name`, and returns its invocation, followed until it ends. */
  invoke<N extends ActionName<T, A>>(
    name: N,
    ...[input, options]: InputThen<InputOf<T, N, A>, FollowOptions>
  ): Promise<Invocation<OutputOf<T, N, A>>> {
    return this.thing.invokeAction<OutputOf<T, N, A>>(name, input, options)
  }

  /** Runs action `name` to its end, and returns its output; `signal` cancels it. */
  run<N extends ActionName<T, A>>(
    name: N,
    ...[input, options]: InputThen<InputOf<T, N, A>, RunOptions>
  ): Promise<OutputOf<T, N, A>> {
    return this.thing.run<OutputOf<T, N, A>>(name, input, options)
  }

  /** Tells `onData` the data of each of event `name`'s occurrences. */
  subscribe<E extends EventName<T, A>>(
    name: E,
    onData: (data: DataOf<T, E, A>) => void,
    options?: ObserveOptions,
  ): () => void {
    return this.thing.subscribeEvent(name, (data) => onData(data as DataOf<T, E, A>), options)
  }
}
