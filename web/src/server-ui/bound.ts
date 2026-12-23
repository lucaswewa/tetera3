/**
 * What a panel's element is bound to (ADR-0011), through P1.10's client (ADR-0022): a property
 * kept up while the element is drawn, observed over its Thing's stream if the description says
 * it is observable, and read every second if not; and the conditions under which elements show.
 *
 * A field's changes are shown at once and held back for `DEBOUNCE` ms, in case another follows,
 * as while typing, dragging a slider or holding a key: then the last is written. A commit (Enter,
 * leaving the field, a slider let go, a choice, a switch turned) writes at once. Once the service
 * has taken a write, a field with `read_back_ms` reads its property again after that long, for
 * hardware that adjusts what it is given. A refused write goes back, with the service's reason
 * (P1.10's `LiveThing`), and the field shows the reason.
 *
 * After microscope's `PropertyControl.vue` and `follow.ts`, on P1.10's `useProperty` in place of
 * microscope's own stream per Thing.
 */
import { computed, onScopeDispose, shallowRef, type ComputedRef } from 'vue'
import { useConnectionStore, useProperty, useThingsStore, type PropertyState } from '../api'
import { findForm } from '../api/td'
import { holds, reads } from './condition'
import { thingOf, type Binding, type Condition } from './types'
import { holdBack, track } from './writes'

/** How long a field holds a change back before it writes it, ms, in case another follows. */
export const DEBOUNCE = 300

/**
 * Why an element bound to `what` of `thing`, as `property “exposure”`, can't be drawn, as people
 * read it: the service doesn't serve the Thing (`served` false), or the Thing lacks it.
 */
export function lacking(thing: string, what: string, served: boolean | undefined): string {
  return served === false
    ? `Not available: there is no ${thing}.`
    : `Not available: ${thing} has no ${what}.`
}

/** A property, as an element of a panel shows it and writes it. */
export interface Bound {
  /** The property's Thing: the element's, or the panel's own. */
  readonly thing: string
  readonly property: string
  /** What is shown: the change held back, else the service's value; undefined until known. */
  readonly value: ComputedRef<unknown>
  /** Whether there is a value to show. */
  readonly known: ComputedRef<boolean>
  /** Whether the service hasn't confirmed the value for 5 s (P1.10). */
  readonly stale: ComputedRef<boolean>
  /** Why it is drawn broken: the panel says its Thing lacks it, or the description does. */
  readonly broken: ComputedRef<string | undefined>
  /** Whether it can be written: its description has a form to write it. */
  readonly writable: ComputedRef<boolean>
  /** Why the service refused the last write; or why it couldn't be read, while nothing is known:
   * a field's error, in its words. */
  readonly problem: ComputedRef<string | undefined>
  /** Whether a change is held back, or a write is on its way. */
  readonly busy: ComputedRef<boolean>
  /** Changes it: shown at once, and written once changes stop for `DEBOUNCE` ms. */
  change(value: unknown): void
  /** Writes the change held back, if any, now. */
  flush(): void
  /** Changes it, and writes it now. */
  set(value: unknown): void
}

/** How an element is bound: its read-back, and whether the panel marks it broken. */
export interface BoundOptions {
  readonly readBackMs?: number | null | undefined
  readonly broken?: boolean | undefined
}

/**
 * `binding`, of the panel whose own Thing is `own`, kept up while the calling component lasts.
 * A change still held back when it goes is written then.
 */
export function useBound(binding: Binding, own: string, options: BoundOptions = {}): Bound {
  const thing = thingOf(binding.thing, own)
  const { property } = binding
  const connection = useConnectionStore()
  const things = useThingsStore()
  const followed = useProperty(thing, property)
  const state = computed((): PropertyState | undefined => followed.state.value)
  const affordance = computed(() => connection.descriptions?.[thing]?.properties?.[property])

  const broken = computed(() => {
    const all = connection.descriptions
    const served = all === undefined ? undefined : all[thing] !== undefined
    const why = lacking(thing, `property “${property}”`, served)
    if (options.broken === true) return why
    if (all === undefined) return undefined
    return affordance.value === undefined ? why : undefined
  })
  const writable = computed(() => {
    const found = affordance.value
    return (
      found !== undefined &&
      found.readOnly !== true &&
      findForm(found.forms, 'writeproperty') !== undefined
    )
  })

  /** The change held back, as an object so that `undefined` can be one. */
  const held = shallowRef<{ readonly value: unknown }>()
  let timer: ReturnType<typeof setTimeout> | undefined
  const readBacks = new Set<ReturnType<typeof setTimeout>>()

  async function write(value: unknown): Promise<void> {
    const live = things.thing(thing)
    if (live === undefined || broken.value !== undefined || !writable.value) return
    const taken = await track(live.write(property, value))
    const after = options.readBackMs
    if (!taken || after === undefined || after === null) return
    const again = setTimeout(() => {
      readBacks.delete(again)
      void live.read(property)
    }, after)
    readBacks.add(again)
  }

  function flush(): void {
    clearTimeout(timer)
    timer = undefined
    const change = held.value
    if (change === undefined) return
    held.value = undefined
    void write(change.value)
  }

  function change(value: unknown): void {
    held.value = { value }
    clearTimeout(timer)
    timer = setTimeout(flush, DEBOUNCE)
  }

  const release = holdBack(flush)
  onScopeDispose(() => {
    flush()
    release()
    for (const again of readBacks) clearTimeout(again)
  })

  return {
    thing,
    property,
    value: computed(() => (held.value === undefined ? state.value?.value : held.value.value)),
    known: computed(() => held.value !== undefined || state.value?.known === true),
    stale: computed(() => state.value?.stale === true),
    broken,
    writable,
    problem: computed(() => {
      const now = state.value
      if (now?.refusal !== undefined) return `Couldn’t set it: ${now.refusal}`
      return now?.known === true || now?.unread === undefined
        ? undefined
        : `Couldn’t read it: ${now.unread}`
    }),
    busy: computed(() => held.value !== undefined || state.value?.writing === true),
    change,
    flush,
    set(value) {
      change(value)
      flush()
    },
  }
}

/**
 * Whether `when` holds, for the panel whose own Thing is `own`, kept up while the calling
 * component lasts: each property it reads followed, a value not known yet read as `null`.
 */
export function useShows(when: Condition | null | undefined, own: string): ComputedRef<boolean> {
  if (when === undefined || when === null) return computed(() => true)
  const key = (b: Binding) => `${thingOf(b.thing, own)}\u0000${b.property}`
  const states = new Map(
    reads(when).map((b) => [key(b), useProperty(thingOf(b.thing, own), b.property).state]),
  )
  return computed(() =>
    holds(when, (b) => {
      const now = states.get(key(b))?.value
      return now?.known === true ? now.value : null
    }),
  )
}
