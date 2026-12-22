/**
 * The client in the app (ADR-0022): the connection and the Things in use, each a Pinia store,
 * and the composables a page uses: `useProperty`, `useEvents` and `useThing`.
 *
 * The client is the app's own, provided under `CLIENT`, or one for the page's origin: a test
 * provides one with a fake `fetch`. The connection starts with the first store that needs it.
 */
import { defineStore } from 'pinia'
import {
  computed,
  hasInjectionContext,
  inject,
  shallowRef,
  watch,
  type App,
  type ComputedRef,
  type InjectionKey,
  type ShallowRef,
} from 'vue'
import { Client } from './client'
import { Connection, shownState } from './connection'
import { LiveThing, type PropertyState, type ThingEvent } from './live'
import { consume } from './thing'
import { TypedThing, type Api, type Generated, type ThingName } from './typed'

/** Where the app provides its client. */
export const CLIENT: InjectionKey<Client> = Symbol('the client of the service')

let pageClient: Client | undefined

/** Provides `client` to `app`, in place of one for the page's origin. */
export function provideClient(app: App, client: Client): void {
  app.provide(CLIENT, client)
}

/** The app's client: the one provided, or one for the page's origin. */
export function useClient(): Client {
  const provided = hasInjectionContext() ? inject(CLIENT, undefined) : undefined
  return provided ?? (pageClient ??= new Client())
}

/**
 * The connection to the service, started: its state, the state the shell shows, the Things'
 * descriptions, and why it failed. P1.11's shell provides `shown` as its `CONNECTION`.
 */
export const useConnectionStore = defineStore('connection', () => {
  const client = useClient()
  const connection = new Connection(client)
  connection.start()
  return {
    client: shallowRef(client) as Readonly<ShallowRef<Client>>,
    connection: shallowRef(connection) as Readonly<ShallowRef<Connection>>,
    state: connection.state,
    shown: computed(() => shownState(connection.state.value)),
    descriptions: connection.descriptions,
    error: connection.error,
    /** Tries to reach the service at once. */
    retry: () => connection.retry(),
  }
})

/** The Things in use, each kept up while it is followed, and paused while the connection is away. */
export const useThingsStore = defineStore('things', () => {
  const connection = useConnectionStore()
  const live = new Map<string, LiveThing>()

  /** Thing `name`, kept up while followed; none until the descriptions are read, nor for a
   * name they lack. */
  function thing(name: string): LiveThing | undefined {
    const td = connection.descriptions?.[name]
    if (td === undefined) return undefined
    let found = live.get(name)
    if (found === undefined) {
      found = new LiveThing(consume(connection.client, name, td))
      found.pause(connection.state !== 'connected')
      live.set(name, found)
    }
    return found
  }

  watch(
    () => connection.descriptions,
    (all) => {
      for (const [name, one] of live) {
        const td = all?.[name]
        if (td !== undefined) one.describe(consume(connection.client, name, td))
      }
    },
  )
  watch(
    () => connection.state,
    (now) => {
      for (const one of live.values()) one.pause(now !== 'connected')
    },
  )

  return { thing }
})

/** Property `property` of Thing `thing`, kept up while the calling scope lasts. */
export interface FollowedProperty {
  /** Its state: undefined until the Thing's description is read. */
  readonly state: ComputedRef<PropertyState | undefined>
  /** Writes it: whether the service took the value. */
  write(value: unknown): Promise<boolean>
}

/**
 * Property `property` of Thing `thing`, kept up while the calling component, or scope, lasts:
 * read every `every` ms unless its stream keeps it.
 */
export function useProperty(thing: string, property: string, every?: number): FollowedProperty {
  const things = useThingsStore()
  const live = computed(() => things.thing(thing))
  watch(
    live,
    (found, _, onCleanup) => {
      if (found !== undefined && found.readable(property)) onCleanup(found.follow(property, every))
    },
    { immediate: true },
  )
  return {
    state: computed(() => live.value?.properties[property]),
    write: async (value) => {
      const found = live.value
      if (found === undefined) throw new Error(`there is no Thing ${thing} to write to`)
      return found.write(property, value)
    },
  }
}

/** Thing `thing`'s `event`s while the calling scope lasts: the newest `keep`, the newest last. */
export function useEvents(
  thing: string,
  event: string,
  keep = 10,
): Readonly<ShallowRef<readonly ThingEvent[]>> {
  const things = useThingsStore()
  const told = shallowRef<readonly ThingEvent[]>([])
  watch(
    () => things.thing(thing),
    (found, _, onCleanup) => {
      if (found === undefined) return
      onCleanup(
        found.onEvent(event, (one) => {
          told.value = [...told.value, one].slice(-keep)
        }),
      )
    },
    { immediate: true },
  )
  return told
}

/** Thing `name` as a typed facade, while its description is known. */
export function useThing<T extends ThingName<A> & string, A extends Api = Generated>(
  name: T,
): ComputedRef<TypedThing<T, A> | undefined> {
  const connection = useConnectionStore()
  return computed(() => {
    const td = connection.descriptions?.[name]
    return td === undefined ? undefined : new TypedThing<T, A>(consume(connection.client, name, td))
  })
}
