/**
 * The Things' state in the app as the service has it (ADR-0022), after Tetera's live Things
 * (its ADR-0039), on server-sent events in place of its sockets: for each Thing in use, its
 * properties kept up and its events told.
 *
 * - **An observable property** is kept by its Thing's shared stream of changes, and read again
 *   each time the stream opens, as teta-wot sends no first value; and 250 ms after a burst of
 *   its values ends, as teta-wot's broker drops a value when too many wait to be sent, and the
 *   last may be the one dropped.
 * - **Any other** is read at the quickest interval any of its followers asked for, 1 s unless
 *   told, and again after each of its Thing's events, as an event may be its change: at most
 *   once every 250 ms, with a last read after a burst.
 * - **One read of a property at a time,** and one more after it if asked meanwhile; a read
 *   begun before a value was told or written is older than that value, and is let go.
 * - **A write shows at once,** and goes back, with the service's reason, if it is refused; once
 *   taken, a polled property is read again, to show what the device made of it.
 * - **A value is stale** once the service hasn't confirmed it for 5 s: an open stream confirms
 *   what it keeps, and a read what it reads.
 * - **While the connection isn't connected,** nothing is polled, as each read would fail; once
 *   it is, everything polled is read at once, and what the stream keeps is read as it opens, or
 *   at once if it opened meanwhile: after a restart, either may come back first.
 */
import { markRaw, reactive } from 'vue'
import { messageOf } from './errors'
import type { ConsumedThing } from './thing'
import { findForm, type ThingDescription } from './td'

/** How often a property its stream doesn't keep is read, unless asked otherwise, ms. */
export const EVERY = 1_000

/** The least time between the reads an event brings, ms. */
export const AFTER_EVENT = 250

/** How long after the last of a burst of a property's values it is read, ms: values told less
 * than this apart are a burst. */
export const SETTLE = 250

/** How long a value may go unconfirmed by the service before it is stale, ms. */
export const STALE = 5_000

/** A property as the app has it. */
export interface PropertyState {
  /** Its value: read, told, or written; undefined until then. */
  value: unknown
  /** Whether it has a value yet. */
  known: boolean
  /** Whether the service hasn't confirmed it for 5 s. */
  stale: boolean
  /** Why it couldn't be read, the last time it was. */
  unread: string | undefined
  /** Why the service refused the last write, if it did. */
  refusal: string | undefined
  /** Whether a write is on its way. */
  writing: boolean
}

/** An event, as its Thing told it. */
export interface ThingEvent {
  readonly name: string
  readonly data: unknown
}

const fresh = (): PropertyState => ({
  value: undefined,
  known: false,
  stale: false,
  unread: undefined,
  refusal: undefined,
  writing: false,
})

/** A Thing in use, kept up from the service through `thing`. */
export class LiveThing {
  readonly name: string
  /** Each property, by name: its state, kept up while it is followed. */
  readonly properties: Record<string, PropertyState>
  #thing: ConsumedThing
  /** The interval each follower of a property asked for, by property. */
  readonly #followers = new Map<string, number[]>()
  readonly #listeners = new Map<string, Set<(event: ThingEvent) => void>>()
  #leaveChanges: (() => void) | undefined
  #changesOpen = false
  #leaveEvents: (() => void) | undefined
  #timer: ReturnType<typeof setInterval> | undefined
  #every: number | undefined
  #afterEvent: ReturnType<typeof setTimeout> | undefined
  #lastEventRead = Number.NEGATIVE_INFINITY
  /** Whether the connection is away: nothing is polled until it is back. */
  #paused = false
  /** The reads on their way, by property, and whether another is wanted after each. */
  readonly #reading = new Map<string, boolean>()
  /** How many values were told or written, by property: a read begun before one is older. */
  readonly #changes = new Map<string, number>()
  /** How many writes are on their way, by property. */
  readonly #writes = new Map<string, number>()
  readonly #staleTimers = new Map<string, ReturnType<typeof setTimeout>>()
  /** When the stream last told each property's value, and the read after its burst. */
  readonly #lastTold = new Map<string, number>()
  readonly #settling = new Map<string, ReturnType<typeof setTimeout>>()

  constructor(thing: ConsumedThing) {
    this.name = thing.name
    this.#thing = thing
    this.properties = reactive(
      Object.fromEntries(Object.keys(thing.td.properties ?? {}).map((key) => [key, fresh()])),
    )
    markRaw(this)
  }

  /** Its description. */
  get description(): ThingDescription {
    return this.#thing.td
  }

  /**
   * Takes the Thing as the service now describes it, after contact was made again: its
   * streams follow the new description's forms, and what is followed is read again.
   */
  describe(thing: ConsumedThing): void {
    if (JSON.stringify(thing.td) === JSON.stringify(this.#thing.td)) {
      this.#thing = thing
      return
    }
    this.#thing = thing
    for (const key of Object.keys(thing.td.properties ?? {})) this.properties[key] ??= fresh()
    this.#leaveChanges?.()
    this.#leaveChanges = undefined
    this.#changesOpen = false
    this.#leaveEvents?.()
    this.#leaveEvents = undefined
    // What the stream keeps is read as it opens; what is polled, now.
    this.#followChanges()
    this.#followEvents()
    this.#schedule()
    if (!this.#paused) for (const property of this.#polled()) void this.read(property)
  }

  /** Whether `property` can be read: it has a form to read it, and isn't only written. */
  readable(property: string): boolean {
    const affordance = this.description.properties?.[property]
    return (
      affordance !== undefined &&
      affordance.writeOnly !== true &&
      findForm(affordance.forms, 'readproperty') !== undefined
    )
  }

  /** Whether the Thing's stream tells `property`'s changes. */
  observed(property: string): boolean {
    const affordance = this.description.properties?.[property]
    return (
      affordance?.observable === true &&
      findForm(this.description.forms, 'observeallproperties', { sse: true }) !== undefined
    )
  }

  /** Keeps `property` up, read every `every` ms if its stream doesn't tell it; the answer leaves. */
  follow(property: string, every: number = EVERY): () => void {
    if (!this.readable(property)) throw new Error(`${this.name} has no ${property} to read`)
    const intervals = this.#followers.get(property) ?? []
    intervals.push(every)
    this.#followers.set(property, intervals)
    if (this.observed(property)) {
      // An open stream has nothing to tell until the value changes: it is read now. One not
      // yet open reads it as it opens.
      if (this.#leaveChanges === undefined) this.#followChanges()
      else if (this.#changesOpen && !this.#paused) void this.read(property)
    } else {
      if (!this.#paused) void this.read(property)
      this.#schedule()
      this.#followEvents()
    }
    let left = false
    return () => {
      if (left) return
      left = true
      intervals.splice(intervals.indexOf(every), 1)
      if (intervals.length > 0) {
        this.#schedule()
        return
      }
      this.#followers.delete(property)
      // Nothing confirms it from now: stale 5 s after the service last did.
      if (!this.#staleTimers.has(property)) this.#unconfirmed(property)
      clearTimeout(this.#settling.get(property))
      this.#settling.delete(property)
      this.#lastTold.delete(property)
      this.#followChanges()
      this.#schedule()
      this.#followEvents()
    }
  }

  /** Whether the connection is away: while it is, nothing is polled. Once it is back, what is
   * polled is read at once, and so is what the stream keeps if the stream is open: one that
   * opened while the connection was away read nothing as it did. */
  pause(paused: boolean): void {
    if (paused === this.#paused) return
    this.#paused = paused
    this.#schedule()
    if (paused) return
    for (const property of this.#polled()) void this.read(property)
    // A stream not yet open reads what it keeps as it opens.
    if (this.#changesOpen) for (const property of this.#observedFollowed()) void this.read(property)
  }

  /** Tells `listener` each of the Thing's `event`s; the answer leaves. */
  onEvent(event: string, listener: (event: ThingEvent) => void): () => void {
    const listeners = this.#listeners.get(event) ?? new Set()
    listeners.add(listener)
    this.#listeners.set(event, listeners)
    this.#followEvents()
    return () => {
      listeners.delete(listener)
      if (listeners.size === 0) this.#listeners.delete(event)
      this.#followEvents()
    }
  }

  /** Reads `property` now, or every property followed. A read already on its way is followed by
   * another, as the value may have changed since it began. */
  async read(property?: string): Promise<void> {
    if (property === undefined) {
      await Promise.all([...this.#followers.keys()].map((name) => this.read(name)))
      return
    }
    if (this.#reading.has(property)) {
      this.#reading.set(property, true)
      return
    }
    try {
      do {
        this.#reading.set(property, false)
        await this.#readOnce(property)
      } while (this.#reading.get(property) === true)
    } finally {
      this.#reading.delete(property)
    }
  }

  /** Writes `value` to `property`: shown at once, and back as it was, with the service's
   * reason, if refused. Whether it was taken. */
  async write(property: string, value: unknown): Promise<boolean> {
    const state = this.properties[property]
    const affordance = this.description.properties?.[property]
    if (state === undefined || findForm(affordance?.forms, 'writeproperty') === undefined) {
      throw new Error(`${this.name} has no ${property} to write`)
    }
    const before = { value: state.value, known: state.known }
    const mark = this.#changed(property)
    this.#writes.set(property, (this.#writes.get(property) ?? 0) + 1)
    Object.assign(state, { value, known: true, refusal: undefined, writing: true })
    let taken = false
    try {
      await this.#thing.writeProperty(property, value)
      taken = true
    } catch (e) {
      // Back as it was, unless another value was told, or written, since.
      if (this.#changes.get(property) === mark) Object.assign(state, before)
      state.refusal = messageOf(e)
    } finally {
      const writes = (this.#writes.get(property) ?? 1) - 1
      this.#writes.set(property, writes)
      state.writing = writes > 0
      // A read begun during the write may have read the value before it.
      this.#changed(property)
    }
    // Taken: what the device made of it is read, unless the stream tells it.
    if (taken && !this.observed(property) && this.#followers.has(property)) void this.read(property)
    return taken
  }

  /** Stops following everything: the Thing is no longer in use. */
  dispose(): void {
    this.#leaveChanges?.()
    this.#leaveChanges = undefined
    this.#leaveEvents?.()
    this.#leaveEvents = undefined
    clearInterval(this.#timer)
    this.#timer = undefined
    this.#every = undefined
    clearTimeout(this.#afterEvent)
    for (const timer of this.#staleTimers.values()) clearTimeout(timer)
    for (const timer of this.#settling.values()) clearTimeout(timer)
    this.#followers.clear()
    this.#listeners.clear()
  }

  /** Counts a change of `property`'s value: the count. */
  #changed(property: string): number {
    const count = (this.#changes.get(property) ?? 0) + 1
    this.#changes.set(property, count)
    return count
  }

  async #readOnce(property: string): Promise<void> {
    const state = this.properties[property]
    if (state === undefined || !this.readable(property)) return
    const mark = this.#changes.get(property) ?? 0
    try {
      const value = await this.#thing.readProperty(property)
      state.unread = undefined
      // A value told, or written, since the read began is newer than the read's.
      if ((this.#changes.get(property) ?? 0) === mark && !state.writing) {
        state.value = value
        state.known = true
      }
      this.#confirm(property)
    } catch (e) {
      state.unread = messageOf(e)
    }
  }

  /** Follows the Thing's stream of changes while an observed property is followed. */
  #followChanges(): void {
    const needed = [...this.#followers.keys()].some((property) => this.observed(property))
    if (needed && this.#leaveChanges === undefined) {
      this.#leaveChanges = this.#thing.observeProperties((name, value) => this.#tell(name, value), {
        onOpen: () => {
          this.#changesOpen = true
          if (this.#paused) return
          for (const property of this.#observedFollowed()) void this.read(property)
        },
        onError: () => this.#broke(),
        onEnd: () => this.#broke(),
      })
    } else if (!needed && this.#leaveChanges !== undefined) {
      this.#leaveChanges()
      this.#leaveChanges = undefined
      this.#changesOpen = false
    }
  }

  /**
   * The stream broke, or failed to open again: nothing confirms what it kept until it opens.
   * Stale 5 s after the stream last confirmed it, however often the stream fails meanwhile.
   */
  #broke(): void {
    this.#changesOpen = false
    for (const property of this.#observedFollowed()) {
      if (!this.#staleTimers.has(property)) this.#unconfirmed(property)
    }
  }

  /** The followed properties the stream keeps. */
  #observedFollowed(): string[] {
    return [...this.#followers.keys()].filter((property) => this.observed(property))
  }

  /** A value the stream told. */
  #tell(property: string, value: unknown): void {
    const state = this.properties[property]
    if (state === undefined || !this.#followers.has(property)) return
    this.#changed(property)
    Object.assign(state, { value, known: true, unread: undefined })
    this.#confirm(property)
    const now = performance.now()
    const last = this.#lastTold.get(property)
    this.#lastTold.set(property, now)
    if (last === undefined || now - last >= SETTLE) return
    // A burst: read once it ends, in case the service dropped its last value.
    clearTimeout(this.#settling.get(property))
    this.#settling.set(
      property,
      setTimeout(() => {
        this.#settling.delete(property)
        void this.read(property)
      }, SETTLE),
    )
  }

  /** The service confirmed `property`: stale in 5 s, unless an open stream keeps it. */
  #confirm(property: string): void {
    const state = this.properties[property]
    if (state === undefined) return
    state.stale = false
    clearTimeout(this.#staleTimers.get(property))
    this.#staleTimers.delete(property)
    if (this.observed(property) && this.#changesOpen && this.#followers.has(property)) return
    this.#unconfirmed(property)
  }

  /** Nothing confirms `property` from now: stale in 5 s. */
  #unconfirmed(property: string): void {
    clearTimeout(this.#staleTimers.get(property))
    this.#staleTimers.set(
      property,
      setTimeout(() => {
        this.#staleTimers.delete(property)
        const state = this.properties[property]
        if (state !== undefined) state.stale = true
      }, STALE),
    )
  }

  /** The properties followed that the stream doesn't keep. */
  #polled(): string[] {
    return [...this.#followers.keys()].filter((property) => !this.observed(property))
  }

  /** Reads what is polled at the quickest interval asked; nothing if nothing is, or while the
   * connection is away. */
  #schedule(): void {
    const intervals = this.#polled().flatMap((property) => this.#followers.get(property) ?? [])
    const every = intervals.length > 0 && !this.#paused ? Math.min(...intervals) : undefined
    if (every === this.#every) return
    clearInterval(this.#timer)
    this.#timer = undefined
    this.#every = every
    if (every !== undefined) {
      this.#timer = setInterval(() => {
        for (const property of this.#polled()) void this.read(property)
      }, every)
    }
  }

  /** Follows the Thing's events while anything needs them: a listener, or a property polled. */
  #followEvents(): void {
    const hasEvents =
      Object.keys(this.description.events ?? {}).length > 0 &&
      findForm(this.description.forms, 'subscribeallevents', { sse: true }) !== undefined
    const needed = hasEvents && (this.#listeners.size > 0 || this.#polled().length > 0)
    if (needed && this.#leaveEvents === undefined) {
      this.#leaveEvents = this.#thing.subscribeEvents((name, data) => this.#event(name, data))
    } else if (!needed && this.#leaveEvents !== undefined) {
      this.#leaveEvents()
      this.#leaveEvents = undefined
      clearTimeout(this.#afterEvent)
      this.#afterEvent = undefined
    }
  }

  #event(name: string, data: unknown): void {
    for (const listener of [...(this.#listeners.get(name) ?? [])]) listener({ name, data })
    this.#readAfterEvent()
  }

  /** What is polled, read again after an event: at once if the last such read was 250 ms ago,
   * else once that much has passed, one read for a burst. */
  #readAfterEvent(): void {
    if (this.#afterEvent !== undefined || this.#paused) return
    const readPolled = () => {
      this.#lastEventRead = performance.now()
      for (const property of this.#polled()) void this.read(property)
    }
    const since = performance.now() - this.#lastEventRead
    if (since >= AFTER_EVENT) {
      readPolled()
      return
    }
    this.#afterEvent = setTimeout(() => {
      this.#afterEvent = undefined
      readPolled()
    }, AFTER_EVENT - since)
  }
}
