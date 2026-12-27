/**
 * Jogs sent to the stage (P1.26), one at a time, the latest winning, as the stage's own jog does
 * (P1.17). teta-wot answers an action's request before the action runs, so two jogs sent at once
 * could run in either order: each is sent once the one before it has ended, and one asked for
 * meanwhile waits, in place of any that waited before it. A stop is a jog too.
 *
 * It tells when a jog comes to be on its way, and when none is any longer: the stage may be
 * still for a moment while one is, as a jog halts the one before it, and moves again once it
 * starts (P1.26's notes, "After the stage's test saw a jog after its stop").
 */
import type { Axes } from './jog'

/** A jog as the stage takes it: how far along each axis, µm, or a stop. */
export interface JogRequest extends Axes {
  readonly stop: boolean
}

/** The jog that halts the stage. */
export const STOP: JogRequest = { x: 0, y: 0, z: 0, stop: true }

/** What a `JogSender` runs its jogs with, and tells. */
export interface SenderOptions {
  /** Runs `jog` on the stage to its end; rejects if it fails. */
  readonly run: (jog: JogRequest) => Promise<unknown>
  /** Told each jog that failed: why. */
  readonly failed: (error: unknown) => void
  /** Told each jog that ran. */
  readonly ran?: () => void
  /** Told when a jog comes to be on its way, `true`, and when none is any longer, `false`. */
  readonly busy?: (sending: boolean) => void
}

/** Sends jogs one at a time, each once the one before it has ended, the latest winning. */
export class JogSender {
  readonly #options: SenderOptions
  #waiting: JogRequest | undefined
  #sending = false

  constructor(options: SenderOptions) {
    this.#options = options
  }

  /** Whether a jog is on its way. */
  get sending(): boolean {
    return this.#sending
  }

  /** Jogs the stage by `by`, µm. */
  jog(by: Axes): void {
    this.#ask({ x: by.x, y: by.y, z: by.z, stop: false })
  }

  /** Halts the stage. */
  stop(): void {
    this.#ask(STOP)
  }

  #ask(jog: JogRequest): void {
    this.#waiting = jog
    if (!this.#sending) void this.#send()
  }

  async #send(): Promise<void> {
    this.#sending = true
    this.#options.busy?.(true)
    while (this.#waiting !== undefined) {
      const jog = this.#waiting
      this.#waiting = undefined
      try {
        await this.#options.run(jog)
        this.#options.ran?.()
      } catch (error) {
        this.#options.failed(error)
      }
    }
    this.#sending = false
    this.#options.busy?.(false)
  }
}
