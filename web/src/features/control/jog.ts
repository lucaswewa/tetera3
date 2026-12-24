/**
 * Jogging the stage (P1.26), ported from microscope's `web/src/control/jog.ts`: the presses of
 * the D-pad, the focus buttons and the keys, turned into jogs, each a displacement in µm that
 * the stage starts at once, halting the jog before it (P1.17).
 */
import type { Direction } from '../../ui/DirectionPad.vue'

/** An amount along each axis: µm, or a direction, -1, 0 or 1. */
export interface Axes {
  readonly x: number
  readonly y: number
  readonly z: number
}

/** What a `JogController` drives. */
export interface JogOptions {
  /** Starts a jog by `by`, µm, in place of any under way. */
  readonly jog: (by: Axes) => void
  /** Stops the stage. */
  readonly stop: () => void
  /** How far one step goes along each axis, µm, signed by the preferences' inversions. */
  readonly steps: () => Axes
  /** Told whenever something comes to be held, or nothing is any longer. */
  readonly held?: (holding: boolean) => void
  /** How often a held jog is renewed, ms. */
  readonly interval?: number
  /** How far ahead a held jog aims, in steps: far enough to keep moving until the next renewal. */
  readonly reach?: number
}

/** How often a held jog is renewed, ms, as in OpenFlexure. */
export const JOG_INTERVAL_MS = 300

/** How far ahead a held jog aims, in steps. */
export const JOG_REACH = 5

/**
 * Directions as the image shows them. The camera sees the slide's plane with x to the right
 * and y down, so ↑, which shows what is above, is −y; focus up is +z.
 */
export const UP: Axes = { x: 0, y: -1, z: 0 }
export const DOWN: Axes = { x: 0, y: 1, z: 0 }
export const LEFT: Axes = { x: -1, y: 0, z: 0 }
export const RIGHT: Axes = { x: 1, y: 0, z: 0 }
export const FOCUS_UP: Axes = { x: 0, y: 0, z: 1 }
export const FOCUS_DOWN: Axes = { x: 0, y: 0, z: -1 }

/** Where each of the D-pad's buttons moves. */
export const PAD: Readonly<Record<Direction, Axes>> = {
  up: UP,
  down: DOWN,
  left: LEFT,
  right: RIGHT,
  'z-up': FOCUS_UP,
  'z-down': FOCUS_DOWN,
}

/**
 * Turns presses into jogs.
 *
 * A press moves one step at once. If it is still held after `interval`, the jog becomes
 * continuous: it is renewed every `interval`, aiming `reach` steps ahead, and the release stops
 * the stage. A tap released isn't stopped, so its step completes. Presses combine (↑ and → move
 * diagonally), and a press of what is held already, such as a key's repeat, is ignored.
 */
export class JogController {
  readonly #held = new Map<string, Axes>()
  readonly #options: JogOptions
  #timer: ReturnType<typeof setInterval> | undefined
  #continuous = false

  constructor(options: JogOptions) {
    this.#options = options
  }

  /** Whether anything is held. */
  get holding(): boolean {
    return this.#held.size > 0
  }

  /** `source`, a key or a button, is pressed, towards `direction`. */
  press(source: string, direction: Axes): void {
    if (this.#held.has(source)) return
    this.#held.set(source, direction)
    if (this.#held.size === 1) this.#options.held?.(true)
    const combined = this.#direction()
    if (this.#continuous) {
      this.#send(combined, this.#reach)
      return
    }
    this.#send(combined, 1)
    this.#timer ??= setInterval(() => {
      this.#continuous = true
      this.#send(this.#direction(), this.#reach)
    }, this.#options.interval ?? JOG_INTERVAL_MS)
  }

  /** `source` is released. */
  release(source: string): void {
    if (!this.#held.delete(source)) return
    const combined = this.#direction()
    if (isStill(combined)) this.#end()
    else if (this.#continuous) this.#send(combined, this.#reach)
    if (this.#held.size === 0) this.#options.held?.(false)
  }

  /** Everything is released: as the window loses the focus, or the page is left. */
  releaseAll(): void {
    if (this.#held.size === 0) return
    this.#held.clear()
    this.#end()
    this.#options.held?.(false)
  }

  get #reach(): number {
    return this.#options.reach ?? JOG_REACH
  }

  #end(): void {
    clearInterval(this.#timer)
    this.#timer = undefined
    if (this.#continuous) this.#options.stop()
    this.#continuous = false
  }

  /** The held directions together, each axis kept to -1, 0 or 1. */
  #direction(): Axes {
    const sum = { x: 0, y: 0, z: 0 }
    for (const direction of this.#held.values()) {
      sum.x += direction.x
      sum.y += direction.y
      sum.z += direction.z
    }
    return { x: Math.sign(sum.x), y: Math.sign(sum.y), z: Math.sign(sum.z) }
  }

  #send(direction: Axes, multiple: number): void {
    if (isStill(direction)) return
    const steps = this.#options.steps()
    this.#options.jog({
      x: direction.x * steps.x * multiple,
      y: direction.y * steps.y * multiple,
      z: direction.z * steps.z * multiple,
    })
  }
}

function isStill(direction: Axes): boolean {
  return direction.x === 0 && direction.y === 0 && direction.z === 0
}
