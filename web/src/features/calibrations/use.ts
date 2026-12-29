/**
 * What the calibrations' parts read (ADR-0039): a record, through the `settings` Thing's `read`,
 * once the service's descriptions are known, and again when a part asks, as after its own run,
 * since `settings` tells only of its own writes; whether the microscope has a Thing; a
 * property's value, followed while the part is shown; and the camera's configuration.
 */
import { computed, shallowRef, watch, type ComputedRef, type ShallowRef } from 'vue'
import { consume, messageOf, useConnectionStore, useProperty, useThingsStore } from '../../api'
import { CAMERA } from './camera'
import { interpret, type Kept, type RecordKind } from './records'
import { why } from './words'

/** The settings store's Thing, which reads every owner's settings and records. */
export const SETTINGS = 'settings'

/** A record, as a part reads it. */
export interface ReadRecord<T> {
  /** As Settings has it. */
  readonly kept: Readonly<ShallowRef<Kept<T>>>
  /** Reads it again; what was read stays shown meanwhile. */
  read(): Promise<void>
}

/** `kind`'s record, read as the descriptions are known, and again with `read`. */
export function useRecord<T>(kind: RecordKind<T>): ReadRecord<T> {
  const connection = useConnectionStore()
  const kept = shallowRef<Kept<T>>({ state: 'reading' })
  let asked = 0
  async function read(): Promise<void> {
    const all = connection.descriptions
    if (all === undefined) {
      kept.value = { state: 'reading' }
      return
    }
    const settings = all[SETTINGS]
    if (settings?.actions?.read === undefined) {
      kept.value = { state: 'unserved' }
      return
    }
    const mine = ++asked
    if (kept.value.state !== 'kept') kept.value = { state: 'reading' }
    try {
      const output = await consume(connection.client, SETTINGS, settings).run('read', {
        owner: kind.owner,
      })
      if (mine === asked) kept.value = interpret(kind, output)
    } catch (e) {
      if (mine === asked) kept.value = { state: 'failed', why: why(messageOf(e)) }
    }
  }
  watch(
    () => connection.descriptions,
    () => void read(),
    { immediate: true },
  )
  return { kept, read }
}

/** Whether the microscope has Thing `name`: undefined until its descriptions are read. */
export function useServed(name: string): ComputedRef<boolean | undefined> {
  const connection = useConnectionStore()
  return computed(() => {
    const all = connection.descriptions
    return all === undefined ? undefined : all[name] !== undefined
  })
}

/** Property `property` of Thing `thing`, followed: its value once known, and how to write it. */
export interface Followed {
  /** Its value: undefined until it is read. */
  readonly value: ComputedRef<unknown>
  /** Why it couldn't be read, if it couldn't. */
  readonly unread: ComputedRef<string | undefined>
  /** Why the service refused the last write, if it did. */
  readonly refusal: ComputedRef<string | undefined>
  /** Writes it: whether the service took it. */
  write(value: unknown): Promise<boolean>
}

/**
 * Property `property` of Thing `thing`, followed while the calling component lasts: read every
 * `every` ms unless its stream keeps it, as `useProperty` reads it.
 */
export function useFollowed(thing: string, property: string, every?: number): Followed {
  const followed = useProperty(thing, property, every)
  return {
    value: computed(() =>
      followed.state.value?.known === true ? followed.state.value.value : undefined,
    ),
    unread: computed(() =>
      followed.state.value?.known === true ? undefined : followed.state.value?.unread,
    ),
    refusal: computed(() => followed.state.value?.refusal),
    write: (value) => followed.write(value),
  }
}

/**
 * The camera's configuration as it applied it (P1.17), in one: its `config`, read as the
 * service's descriptions are known, at the start and again after any break, then each of its
 * `configured` events', which tell the same value as it changes. `null` where the camera serves
 * no `config` and has told none, or it couldn't be read; undefined until it is known.
 */
export function useCameraConfig(): ComputedRef<unknown> {
  const connection = useConnectionStore()
  const things = useThingsStore()
  /** The newest configuration known, read or told: undefined until one is. */
  const known = shallowRef<unknown>(undefined)
  /** Whether the last read failed while none was known. */
  const unread = shallowRef(false)
  let asked = 0
  let told = 0
  async function read(): Promise<void> {
    const camera = connection.descriptions?.[CAMERA]
    if (camera?.properties?.config === undefined) return
    const mine = ++asked
    const mark = told
    try {
      const value = await consume(connection.client, CAMERA, camera).readProperty('config')
      // One told since the read began is as new as the read's, or newer.
      if (mine === asked && told === mark) known.value = value
      unread.value = false
    } catch {
      if (mine === asked) unread.value = known.value === undefined
    }
  }
  watch(
    () => connection.descriptions,
    () => void read(),
    { immediate: true },
  )
  watch(
    () => things.thing(CAMERA),
    (found, _, onCleanup) => {
      if (found === undefined) return
      onCleanup(
        found.onEvent('configured', (event) => {
          told += 1
          known.value = event.data
          unread.value = false
        }),
      )
    },
    { immediate: true },
  )
  return computed(() => {
    const camera = connection.descriptions?.[CAMERA]
    if (camera === undefined) return undefined
    if (known.value !== undefined) return known.value
    return camera.properties?.config === undefined || unread.value ? null : undefined
  })
}
