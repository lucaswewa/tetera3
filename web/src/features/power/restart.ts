// A restart of Tetera's service, followed from the Power tab (P2.18), after Tetera's connection's
// `expectRestart` at `407aeb6`, with which its shell said *Restarting* while the server was away.
// Here the tab says it, as the connection (P1.10) and the shell's banner (P1.11) are other
// phases': the banner says the service is away as for any break, and the tab says why.
//
// Once a restart is confirmed, the service stops, then starts again: the connection breaks, and
// makes contact by itself once the service answers (ADR-0022). What tells the new run from the old
// one still answering is `system`'s `started`, which a new run says anew: it is read before the
// restart is confirmed, then every second while the connection is up, and at once when it is up
// again, until it changes. When it couldn't be read before, the connection going and coming back
// is taken for the restart. Late, after two minutes, the tab says so, and goes on following.
import { computed, onScopeDispose, shallowRef, watch, type ComputedRef } from 'vue'
import { useConnectionStore, useThing } from '../../api'
import { clockTime } from '../status'

/** How often `started` is read while a restart is followed and the connection is up, ms. */
export const EVERY = 1_000

/** How long a restart may take before the tab says it is late, ms. */
export const LATE = 120_000

/**
 * Where a restart stands: confirmed, the old run still answering; the service away; back, a new
 * run answering; or late, not back within `LATE`.
 */
export type Phase = 'waiting' | 'away' | 'back' | 'late'

/** A restart, followed. */
export interface Restart {
  readonly phase: Phase
  /** When the new run started, once it is back, if it could be read. */
  readonly started?: string | undefined
  /** Whether the connection is up: a late restart's words follow it. */
  readonly connected: boolean
}

/** The words for `restart`. */
export function restartSaid(restart: Restart): string {
  switch (restart.phase) {
    case 'waiting':
      return 'Tetera’s service restarts: the app comes back by itself once it answers again.'
    case 'away':
      return 'Tetera’s service is restarting. The app comes back by itself once it answers.'
    case 'back':
      return restart.started === undefined
        ? 'Tetera’s service is back.'
        : `Tetera’s service is back: it started again at ${clockTime(restart.started)}.`
    case 'late':
      return restart.connected
        ? 'Tetera’s service hasn’t restarted within 2 minutes: its restart may have failed. ' +
            'Ask again, or restart it in Windows’ Services.'
        : 'Tetera’s service isn’t back after 2 minutes. The app keeps trying; if it doesn’t ' +
            'come back, start the service in Windows’ Services.'
  }
}

/** A restart followed, and how a page follows one. */
export interface Following {
  /** The restart followed, or last followed: none before the first. */
  readonly restart: ComputedRef<Restart | undefined>
  /** `system`'s `started`, read now: none if it can't be. */
  started(): Promise<string | undefined>
  /**
   * Follows a restart, from a run that had started at `before`, if that was read: the one
   * followed before is let go.
   */
  follow(before: string | undefined): void
  /** Lets the restart followed go, as a confirmation refused restarts nothing. */
  stop(): void
}

/** Where a restart followed is: back, at the new run's start if it was read, and late. */
interface Followed {
  readonly back?: { readonly started: string | undefined }
  readonly late: boolean
}

/** Follows a restart of the service while the calling scope lasts. */
export function useRestart(): Following {
  const connection = useConnectionStore()
  const system = useThing('system')
  const followed = shallowRef<Followed>()
  const connected = computed(() => connection.state === 'connected')

  let unwatch: (() => void) | undefined
  let reading: ReturnType<typeof setTimeout> | undefined
  let lateTimer: ReturnType<typeof setTimeout> | undefined
  /** Each follow, counted: an answer for an older one is let go. */
  let generation = 0

  async function started(): Promise<string | undefined> {
    const thing = system.value
    if (thing === undefined) return undefined
    try {
      const value: unknown = await thing.read('started')
      return typeof value === 'string' ? value : undefined
    } catch {
      return undefined
    }
  }

  function quiet(): void {
    unwatch?.()
    unwatch = undefined
    clearTimeout(reading)
    clearTimeout(lateTimer)
    reading = undefined
  }

  function stop(): void {
    generation += 1
    quiet()
    followed.value = undefined
  }

  function follow(before: string | undefined): void {
    stop()
    const mine = generation
    const current = () => mine === generation && followed.value?.back === undefined
    let away = false
    /** Each read begun, counted: one whose answer comes after the connection broke is let go. */
    let pass = 0
    followed.value = { late: false }

    const isBack = (now: string | undefined): boolean =>
      before === undefined ? away : now !== undefined && now !== before
    const came = (now: string | undefined) => {
      quiet()
      followed.value = { late: false, back: { started: now } }
    }
    /** Reads `started` at once, then every `EVERY` ms, while the connection is up. */
    const read = async () => {
      const asked = ++pass
      reading = undefined
      const now = await started()
      if (!current() || asked !== pass || !connected.value) return
      if (isBack(now)) came(now)
      else reading = setTimeout(() => void read(), EVERY)
    }

    unwatch = watch(
      connected,
      (up) => {
        clearTimeout(reading)
        reading = undefined
        pass += 1
        if (!up) {
          away = true
          return
        }
        void read()
      },
      { immediate: true },
    )
    lateTimer = setTimeout(() => {
      if (current()) followed.value = { ...followed.value, late: true }
    }, LATE)
  }

  onScopeDispose(stop)

  const restart = computed<Restart | undefined>(() => {
    const now = followed.value
    if (now === undefined) return undefined
    const up = connected.value
    if (now.back !== undefined) return { phase: 'back', started: now.back.started, connected: up }
    if (now.late) return { phase: 'late', connected: up }
    return { phase: up ? 'waiting' : 'away', connected: up }
  })

  return { restart, started, follow, stop }
}
