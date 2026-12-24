/**
 * The Control tab's preferences, kept in this browser between visits, as the live image's are
 * (P1.20), after microscope's `web/src/control/navigation.ts`: how far a press of the D-pad, an
 * arrow key or Page Up or Down, or a notch of the wheel, moves the stage along each axis; and
 * which axes a press moves the other way, for a camera that sees the stage turned or mirrored.
 * Settings (P1.28) changes them through this store too.
 *
 * The inversions are the app's own: which way a press moves. The stage's frame has inversions of
 * its own, its `axis_inverted`, which the service keeps: which way the stage counts. Neither
 * changes the other.
 */
import { defineStore } from 'pinia'
import { ref, watch } from 'vue'
import type { Axes } from './jog'

/** Where the preferences are kept, in the browser's storage, as JSON. */
export const CONTROL_PREFERENCES_KEY = 'tetera.control'

/** An axis of the stage. */
export type Axis = 'x' | 'y' | 'z'

/** The stage's axes, in order. */
export const AXES: readonly Axis[] = ['x', 'y', 'z']

/** How far a press moves the stage along each axis, µm. */
export type Steps = Record<Axis, number>

/** Which axes a press moves the other way. */
export type Inversion = Record<Axis, boolean>

/** What is kept. */
export interface ControlPreferences {
  readonly steps: Readonly<Steps>
  readonly invert: Readonly<Inversion>
}

/** The least and the most a step may be, µm. */
export const STEP_LIMITS = { min: 0.1, max: 10_000 } as const

/**
 * The preferences before any is chosen: Tetera's first steps (its
 * `web/src/features/stage/stage.ts`), 100 µm in x and y and 5 µm in z, and no axis inverted.
 */
export const DEFAULT_CONTROL_PREFERENCES: ControlPreferences = {
  steps: { x: 100, y: 100, z: 5 },
  invert: { x: false, y: false, z: false },
}

/** Whether `value` can be a step: a number of µm within the limits. */
export function isStep(value: unknown): value is number {
  return (
    typeof value === 'number' &&
    Number.isFinite(value) &&
    value >= STEP_LIMITS.min &&
    value <= STEP_LIMITS.max
  )
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

/** The preferences kept as `kept`: each one that can't be read takes its default. */
export function readControlPreferences(kept: string | null | undefined): ControlPreferences {
  let read: unknown
  try {
    read = JSON.parse(kept ?? 'null')
  } catch {
    read = null
  }
  const given = isRecord(read) ? read : {}
  const steps = isRecord(given.steps) ? given.steps : {}
  const invert = isRecord(given.invert) ? given.invert : {}
  const step = (axis: Axis) => {
    const value = steps[axis]
    return isStep(value) ? value : DEFAULT_CONTROL_PREFERENCES.steps[axis]
  }
  const inverted = (axis: Axis) => {
    const value = invert[axis]
    return typeof value === 'boolean' ? value : DEFAULT_CONTROL_PREFERENCES.invert[axis]
  }
  return {
    steps: { x: step('x'), y: step('y'), z: step('z') },
    invert: { x: inverted('x'), y: inverted('y'), z: inverted('z') },
  }
}

function kept(): string | null {
  try {
    return localStorage.getItem(CONTROL_PREFERENCES_KEY)
  } catch {
    return null
  }
}

/** The Control tab's preferences: changed here, kept at once. */
export const useControlPreferences = defineStore('control-preferences', () => {
  const first = readControlPreferences(kept())
  const steps = ref<Steps>({ ...first.steps })
  const invert = ref<Inversion>({ ...first.invert })
  watch(
    [steps, invert],
    () => {
      try {
        const value = { steps: steps.value, invert: invert.value }
        localStorage.setItem(CONTROL_PREFERENCES_KEY, JSON.stringify(value))
      } catch {
        // A browser that keeps nothing still has the choice, for this visit.
      }
    },
    { deep: true },
  )

  /**
   * A step along each axis, µm, signed by its inversion: what a press towards + moves. A step
   * that can't be one, as one set from elsewhere may be, is its default.
   */
  function signedSteps(): Axes {
    const signed = (axis: Axis) => {
      const step = isStep(steps.value[axis])
        ? steps.value[axis]
        : DEFAULT_CONTROL_PREFERENCES.steps[axis]
      return invert.value[axis] ? -step : step
    }
    return { x: signed('x'), y: signed('y'), z: signed('z') }
  }

  return { steps, invert, signedSteps }
})
