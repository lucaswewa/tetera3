// The instrument's status in the app (P1.21), after Tetera's `web/src/features/status/status.ts`:
// the `status` Thing's `status`, read every second while something follows it and the connection
// is up. It is read, not followed by the Thing's stream of events: the indicator follows it on
// every tab, and a stream would hold one of the browser's six connections there for good
// (ADR-0022). It is Unknown until it is read, once it hasn't been confirmed for 5 s, and while the
// connection is lost; why it couldn't be read is kept.
import { defineStore } from 'pinia'
import { computed, onScopeDispose, ref, shallowRef, watch } from 'vue'
import { messageOf, useConnectionStore, useThing } from '../../api'
import { readStatus, type Shown, type Status } from './levels'

/** How long after a read ends the next begins, ms. */
export const EVERY = 1_000

/** How long a status may go unconfirmed before it is Unknown, ms. */
export const STALE = 5_000

export const useStatusStore = defineStore('instrument status', () => {
  const connection = useConnectionStore()
  const thing = useThing('status')

  /** The status as the service last said it, if it has. */
  const status = shallowRef<Status>()
  /** Whether it was confirmed within the last 5 s. */
  const fresh = ref(false)
  /** Why the last read failed, if it did. */
  const unread = ref<string>()
  /** How many follow it: it is read only while some do. */
  const followers = ref(0)

  let timer: ReturnType<typeof setTimeout> | undefined
  let staleTimer: ReturnType<typeof setTimeout> | undefined
  let reading = false

  /** Whether it should be read: followed, the connection up, and the Thing described. */
  const wanted = computed(
    () => followers.value > 0 && connection.state === 'connected' && thing.value !== undefined,
  )

  /** Confirmed now: Unknown in 5 s unless confirmed again. */
  function confirmed(): void {
    fresh.value = true
    clearTimeout(staleTimer)
    staleTimer = setTimeout(() => (fresh.value = false), STALE)
  }

  /** Reads it, unless a read is under way, then again a second after it ends, while wanted. */
  async function read(): Promise<void> {
    const found = thing.value
    if (found === undefined || reading) return
    reading = true
    clearTimeout(timer)
    timer = undefined
    try {
      const value = readStatus(await found.read('status'))
      if (value === undefined) {
        unread.value = 'the service said something that isn’t a status'
      } else {
        status.value = value
        unread.value = undefined
        confirmed()
      }
    } catch (error) {
      unread.value = messageOf(error)
    } finally {
      reading = false
      if (wanted.value) timer = setTimeout(() => void read(), EVERY)
    }
  }

  // Read at once when it becomes wanted, as when the connection is back; stopped when it isn't.
  watch(
    wanted,
    (now) => {
      if (!now) {
        clearTimeout(timer)
        timer = undefined
      } else if (timer === undefined) void read()
    },
    { immediate: true },
  )

  /** The level shown: the status's while it holds, Unknown otherwise. */
  const level = computed<Shown>(() => {
    const known = status.value
    if (known === undefined || !fresh.value || connection.state === 'lost') return 'unknown'
    return known.level
  })

  /** Whether the service offers the status at all. */
  const offered = computed(() => thing.value !== undefined)

  /** Follows it: read while any follows it. The answer leaves. */
  function follow(): () => void {
    followers.value += 1
    let left = false
    return () => {
      if (left) return
      left = true
      followers.value -= 1
    }
  }

  return { status, level, fresh, unread, offered, follow }
})

/** The instrument's status, followed while the calling component, or scope, lasts. */
export function useInstrumentStatus(): ReturnType<typeof useStatusStore> {
  const store = useStatusStore()
  onScopeDispose(store.follow())
  return store
}
