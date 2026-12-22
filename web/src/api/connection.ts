/**
 * The connection to the service (ADR-0022), after microscope's connection model (its ADR-0015)
 * and Tetera's connection (its ADR-0039):
 *
 * - **Contact** is reading the Things' descriptions: at the start, and again after any break,
 *   as a service that restarted may serve other Things.
 * - **A heartbeat** reads teta-wot's list of Things, `things/`, every 2 s, within 2 s. A
 *   heartbeat that fails is a break. A call that had no answer, or one of 5xx, or a stream
 *   that broke, brings the heartbeat forward while connected. A list whose names changed reads
 *   the descriptions again.
 * - **After a break,** contact is tried at once, then after 250 ms, doubling to 4 s, however
 *   many calls fail meanwhile. The connection is lost 5 s after the last contact, and tries on.
 * - **Once contact is made again,** the streams' waits are cut short, so that they open at once.
 *
 * Its states: `connecting` until the first contact, then `connected`, and `reconnecting` after
 * a break until contact is made again, or `lost` once 5 s have gone by without it. The
 * descriptions are kept while it is away.
 */
import { markRaw, readonly, shallowRef, type Ref, type ShallowRef } from 'vue'
import type { Client } from './client'
import { ApiError, unanswered } from './errors'
import type { ThingDescription } from './td'

/** How often the heartbeat reads `things/`, ms. */
export const HEARTBEAT = 2_000

/** How long the heartbeat waits for its answer, ms. */
export const HEARTBEAT_LIMIT = 2_000

/** How long contact waits for the descriptions, ms. */
export const CONTACT_LIMIT = 5_000

/** The first wait before contact is tried again, ms: each is twice the last. */
export const FIRST_CONTACT_RETRY = 250

/** The longest wait before contact is tried again, ms. */
export const LONGEST_CONTACT_RETRY = 4_000

/** How long after the last contact the connection is lost, ms. */
export const LOST_AFTER = 5_000

/** Where the connection stands. */
export type ConnectionState = 'connecting' | 'connected' | 'reconnecting' | 'lost'

/** The states the shell shows (P1.11): its banner's. */
export type ShownState = 'connected' | 'reconnecting' | 'lost'

/**
 * The state the shell shows for `state`: before the first contact, nothing yet, as a page
 * that loads makes contact at once; it is lost after 5 s without.
 */
export function shownState(state: ConnectionState): ShownState {
  return state === 'connecting' ? 'connected' : state
}

/** The Things' descriptions, by name. */
export type Descriptions = Readonly<Record<string, ThingDescription>>

/** The connection to the service of `client`. */
export class Connection {
  readonly client: Client
  readonly #state = shallowRef<ConnectionState>('connecting')
  readonly #descriptions = shallowRef<Descriptions | undefined>(undefined)
  readonly #error = shallowRef<ApiError | undefined>(undefined)
  /** Where it stands. */
  readonly state: Readonly<Ref<ConnectionState>> = readonly(this.#state)
  /** The Things' descriptions, read at the last contact: a new object at each. */
  readonly descriptions: Readonly<ShallowRef<Descriptions | undefined>> = this.#descriptions
  /** Why the last contact, or heartbeat, failed; none once contact is made. */
  readonly error: Readonly<ShallowRef<ApiError | undefined>> = this.#error
  /** Each start, stop or contact begun: an answer to an older one is let go. */
  #generation = 0
  #started = false
  #busy = false
  #timer: ReturnType<typeof setTimeout> | undefined
  #lostTimer: ReturnType<typeof setTimeout> | undefined
  #wait = FIRST_CONTACT_RETRY
  #lastContact = 0
  #leaveTrouble: (() => void) | undefined

  constructor(client: Client) {
    this.client = client
    // Never made reactive: a proxy can't reach its private fields.
    markRaw(this)
  }

  /** Starts following the service, if not yet. */
  start(): void {
    if (this.#started) return
    this.#started = true
    this.#generation += 1
    this.#state.value = 'connecting'
    this.#lastContact = performance.now()
    this.#leaveTrouble = this.client.onTrouble(() => this.check())
    this.#armLost()
    void this.#contact()
  }

  /** Stops following it: its state and descriptions stay as they were. */
  stop(): void {
    this.#started = false
    this.#generation += 1
    this.#busy = false
    clearTimeout(this.#timer)
    clearTimeout(this.#lostTimer)
    this.#lostTimer = undefined
    this.#leaveTrouble?.()
    this.#leaveTrouble = undefined
  }

  /**
   * Checks the service at once, with a heartbeat, while connected: a call that had no answer
   * may mean it has gone. While it isn't connected, contact goes on at its own waits, however
   * many calls and streams fail meanwhile.
   */
  check(): void {
    if (!this.#started || this.#busy || this.#state.value !== 'connected') return
    clearTimeout(this.#timer)
    void this.#beat()
  }

  /** Tries contact at once, after a failure, from the first wait again. */
  retry(): void {
    if (!this.#started || this.#state.value === 'connected') return
    this.#wait = FIRST_CONTACT_RETRY
    if (!this.#busy) {
      clearTimeout(this.#timer)
      void this.#contact()
    }
  }

  #schedule(task: () => Promise<void>, ms: number): void {
    clearTimeout(this.#timer)
    this.#timer = setTimeout(() => void task(), ms)
  }

  /** Arms the loss: 5 s after the last contact, unless contact is made first. */
  #armLost(): void {
    if (this.#lostTimer !== undefined) return
    const left = Math.max(0, this.#lastContact + LOST_AFTER - performance.now())
    this.#lostTimer = setTimeout(() => {
      this.#lostTimer = undefined
      if (this.#state.value !== 'connected') this.#state.value = 'lost'
    }, left)
  }

  #contacted(): void {
    this.#lastContact = performance.now()
    clearTimeout(this.#lostTimer)
    this.#lostTimer = undefined
    this.#error.value = undefined
  }

  /** Reads the descriptions: connected if that works, and tried again after a wait if not. */
  async #contact(): Promise<void> {
    const generation = ++this.#generation
    this.#busy = true
    try {
      const read = await this.client.descriptions({ timeLimit: CONTACT_LIMIT })
      if (generation !== this.#generation) return
      this.#busy = false
      const back = this.#state.value !== 'connected'
      this.#contacted()
      this.#descriptions.value = read
      this.#wait = FIRST_CONTACT_RETRY
      this.#state.value = 'connected'
      if (back) this.client.wake()
      this.#schedule(() => this.#beat(), HEARTBEAT)
    } catch (e) {
      if (generation !== this.#generation) return
      this.#busy = false
      this.#broke(e)
      this.#schedule(() => this.#contact(), this.#wait)
      this.#wait = Math.min(this.#wait * 2, LONGEST_CONTACT_RETRY)
    }
  }

  /** Reads the list of Things: the next heartbeat, or contact again if its names changed. */
  async #beat(): Promise<void> {
    const generation = ++this.#generation
    this.#busy = true
    try {
      const things = await this.client.things({ timeLimit: HEARTBEAT_LIMIT })
      if (generation !== this.#generation) return
      this.#busy = false
      this.#contacted()
      if (sameNames(Object.keys(things), Object.keys(this.#descriptions.value ?? {}))) {
        this.#schedule(() => this.#beat(), HEARTBEAT)
      } else {
        void this.#contact()
      }
    } catch (e) {
      if (generation !== this.#generation) return
      this.#busy = false
      this.#broke(e)
      this.#wait = FIRST_CONTACT_RETRY
      void this.#contact()
    }
  }

  /** A failure: reconnecting, if it was connected, and lost 5 s after the last contact. */
  #broke(e: unknown): void {
    this.#error.value = e instanceof ApiError ? e : unanswered('network', e)
    if (this.#state.value === 'connected') this.#state.value = 'reconnecting'
    this.#armLost()
  }
}

/** Whether two lists hold the same names, in any order. */
function sameNames(a: readonly string[], b: readonly string[]): boolean {
  if (a.length !== b.length) return false
  const names = new Set(b)
  return a.every((name) => names.has(name))
}
