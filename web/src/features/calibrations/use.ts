/**
 * What the calibrations' parts read (ADR-0039): a record, through the `settings` Thing's `read`,
 * once the service's descriptions are known, and again when a part asks, as after its own run,
 * since `settings` tells only of its own writes; whether the microscope has a Thing; and a
 * property's value, followed while the part is shown.
 */
import { computed, shallowRef, watch, type ComputedRef, type ShallowRef } from 'vue'
import { consume, messageOf, useConnectionStore, useProperty } from '../../api'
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
 * Property `property` of Thing `thing`, followed, where the Thing has it: `null` where it hasn't,
 * as a service from before it has none, or where it can't be read, and undefined until it is.
 * For what a part can go without: it goes on as if it weren't served.
 */
export function useOptional(thing: string, property: string, every?: number): ComputedRef<unknown> {
  const connection = useConnectionStore()
  const followed = useFollowed(thing, property, every)
  return computed(() => {
    const td = connection.descriptions?.[thing]
    if (td === undefined) return undefined
    if (td.properties?.[property] === undefined || followed.unread.value !== undefined) return null
    return followed.value.value
  })
}
