/**
 * Actions' invocations (ADR-0022), after Tetera's actions (its ADR-0039) and microscope's
 * invocations (its ADR-0014). teta-wot answers an action's `POST` with a 201 and the
 * invocation, which is followed at its address until it ends: first after 50 ms, each wait half
 * as long again, to the millisecond, up to 1 s. Its output is then the action's answer; an end
 * in `error`, or a cancel by anyone but its caller, is an `ApiError`.
 *
 * A poll that has no answer, or one of 5xx, is tried again at the next wait: following
 * outlasts a service's hiccup. One of 4xx ends it, as the invocation is gone: a service that
 * restarted keeps none.
 */
import { markRaw } from 'vue'
import type { Client, RequestOptions } from './client'
import { ApiError, ended, unanswered } from './errors'
import type { components } from './generated/schema'

/** The first wait, ms. */
export const FIRST_POLL = 50

/** How much longer each wait is than the one before. */
export const GROWTH = 1.5

/** The longest wait, ms. */
export const LONGEST_POLL = 1_000

/** Where an invocation is in its life. */
export type InvocationStatus = components['schemas']['InvocationStatus']

/** An invocation, as lists show it. */
export type InvocationSummary = components['schemas']['InvocationSummary']

/** An invocation, as the service keeps it: its input, output, log and error too. */
export type InvocationRecord = components['schemas']['Invocation']

/** The statuses an invocation ends in. */
export const ENDS: readonly InvocationStatus[] = ['completed', 'error', 'cancelled']

/** How an invocation is followed. */
export interface FollowOptions {
  /** Stops following, but leaves the action running: `done` rejects as `aborted`. */
  signal?: AbortSignal | undefined
  /** Told each record as it is read. */
  onUpdate?: ((record: InvocationRecord) => void) | undefined
}

/** An action running on the service, followed until it ends. */
export class Invocation<Output = unknown> {
  /** The latest record. */
  record: InvocationRecord
  /** The last record, once it has ended. Rejects if following fails or is stopped. */
  readonly done: Promise<InvocationRecord>
  /** Its address: where it is read, and cancelled. */
  readonly url: URL
  readonly #client: Client
  readonly #stop = new AbortController()

  constructor(client: Client, record: InvocationRecord, url: URL, options: FollowOptions = {}) {
    this.#client = client
    this.record = record
    this.url = url
    markRaw(this)
    const { signal } = options
    const stop = () => this.#stop.abort(signal?.reason)
    if (signal?.aborted === true) stop()
    else signal?.addEventListener('abort', stop, { once: true })
    this.done = this.#follow(options.onUpdate)
    // `done` is often never awaited: its rejection isn't to be reported as unhandled. Once it
    // has settled, the caller's signal lets go of the invocation: a signal that lasts as long
    // as a page would otherwise keep every one it ran.
    this.done.catch(() => undefined).finally(() => signal?.removeEventListener('abort', stop))
  }

  /** Its ID. */
  get id(): string {
    return this.record.id
  }

  /** Whether it has ended. */
  get ended(): boolean {
    return ENDS.includes(this.record.status)
  }

  async #follow(onUpdate?: (record: InvocationRecord) => void): Promise<InvocationRecord> {
    const signal = this.#stop.signal
    let wait = FIRST_POLL
    while (!this.ended) {
      try {
        await this.#client.pause(Math.round(wait), signal)
      } catch (e) {
        throw unanswered('aborted', e)
      }
      wait = Math.min(wait * GROWTH, LONGEST_POLL)
      try {
        this.record = await this.read({ signal })
      } catch (e) {
        if (e instanceof ApiError && e.transient) continue
        throw e
      }
      onUpdate?.(this.record)
    }
    return this.record
  }

  /** The record as it is now, read from the service. */
  async read(options: RequestOptions = {}): Promise<InvocationRecord> {
    return (await this.#client.request(this.url, options)) as InvocationRecord
  }

  /**
   * Its output, once it has completed. Rejects with an `ApiError` if it didn't: `cancelled`,
   * `busy` if the instrument's lock was taken, else `failed`.
   */
  async output(): Promise<Output> {
    const record = await this.done
    if (record.status === 'completed') return record.output as Output
    throw ended(record)
  }

  /**
   * Asks the service to cancel it. An action stops where it checks, so `done` says when it
   * has. One that has ended already, or is gone, is left as it is.
   */
  async cancel(options: RequestOptions = {}): Promise<void> {
    try {
      await this.#client.request(this.url, { ...options, method: 'DELETE' })
    } catch (e) {
      // teta-wot answers 503 for an invocation that has ended, 404 for one it no longer keeps.
      if (e instanceof ApiError && (e.status === 503 || e.status === 404)) return
      throw e
    }
  }

  /** Stops following it, and leaves it running: `done` rejects as `aborted`. */
  stop(): void {
    this.#stop.abort()
  }
}

/**
 * Follows `invocation` to its end, and returns its output, or throws an `ApiError`. When
 * `signal` aborts first, the invocation is cancelled on the service, unless a last look finds
 * it has ended, and the error is `aborted`.
 */
export async function finish<Output>(
  invocation: Invocation<Output>,
  signal?: AbortSignal,
): Promise<Output> {
  try {
    await invocation.done
  } catch (e) {
    if (signal?.aborted !== true) throw e
    // A quick action ends in the time of a wait: asked to cancel it, the service would refuse,
    // and the browser show the refusal in its console (Tetera's P4.08a″).
    const last = await invocation.read().catch(() => undefined)
    if (last === undefined || !ENDS.includes(last.status)) {
      await invocation.cancel().catch(() => undefined)
    }
    throw unanswered('aborted', e)
  }
  return invocation.output()
}
