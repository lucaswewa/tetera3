/**
 * The stage as Settings can tell it now, and what follows for its record (P3.05, ADR-0044):
 * whether it was measured on another stage, how each end was found, and the backlash
 * compensation its measurement gives.
 *
 * The record's positions count in the frame the stage counted in when they were measured. The
 * `stage` Thing serves its travel in the stage's own frame, and not the zero `set_zero_position`
 * set since, which isn't kept: so Settings shows them as they were counted, and says so.
 */
import type { AxisRange, Found, MeasuredBacklash, StageId } from './records'
import { isNumber, isObject } from './records'
import { formatNumber, listed, micrometres } from './words'

/** The stage's Thing. */
export const STAGE = 'stage'

/** The axes a range and a backlash are measured along. */
export const PLANE = ['x', 'y'] as const

/** One of them. */
export type PlaneAxis = (typeof PLANE)[number]

/** The stage now, from its Thing's `capabilities`: its model, its step and each axis's length. */
export function stageNow(capabilities: unknown): StageId | undefined {
  if (!isObject(capabilities) || typeof capabilities.model !== 'string') return undefined
  if (!isNumber(capabilities.resolution)) return undefined
  const axes = Array.isArray(capabilities.axes) ? capabilities.axes.filter(isObject) : []
  const length = (axis: string) => {
    const travel = axes.find((a) => a.axis === axis)?.travel
    return isObject(travel) && isNumber(travel.min) && isNumber(travel.max)
      ? travel.max - travel.min
      : 0
  }
  return {
    model: capabilities.model,
    step_um: capabilities.resolution,
    travel_um: { x: length('x'), y: length('y'), z: length('z') },
  }
}

/**
 * How `then`, the stage a record was measured on, differs from `now`, each part as a sentence
 * says it: none where it is the same stage, of the same model, its step the same, and each axis
 * travelling as far to within half a step (`StageId::is_same`).
 */
export function stageDifferences(then: StageId, now: StageId): string[] {
  const step = Math.max(Math.abs(then.step_um), Math.abs(now.step_um))
  const near = Math.max(step / 2, 1e-9)
  const said: string[] = []
  if (then.model !== now.model) said.push(`another stage, the ${then.model}`)
  if (Math.abs(then.step_um - now.step_um) > 1e-9 * step) {
    said.push(`a step of ${micrometres(then.step_um, 4)}`)
  }
  for (const axis of ['x', 'y', 'z'] as const) {
    if (Math.abs(then.travel_um[axis] - now.travel_um[axis]) > near) {
      said.push(`${axis} travelling ${micrometres(then.travel_um[axis])}`)
    }
  }
  return said
}

/** What a stale record was measured on, as a sentence says it. */
export function stageStaleWords(then: StageId, now: StageId): string | undefined {
  const said = stageDifferences(then, now)
  return said.length === 0 ? undefined : `It was measured on ${listed(said)}.`
}

/** How an end was found, as Settings says it beside the end: a limit is said to be one. */
export function foundWords(found: Found): string {
  if (found === 'image') return 'found by the image'
  if (found === 'travel') return 'at the stage’s travel: a limit, not the stage’s end'
  return 'at the search’s bound: a limit, not the stage’s end'
}

/** The parasitic z of `range`, as a sentence says it, if autofocus measured it. */
export function focusWords(range: AxisRange): string | undefined {
  if (range.focus === null) return undefined
  const z = (um: number) => `${um > 0 ? '+' : ''}${micrometres(um)}`
  return `The focus moved ${z(range.focus.at_min_um)} in z at the low end, and ${z(range.focus.at_max_um)} at the high end.`
}

/** The stage's backlash compensation, in steps along each axis, as `backlash_steps` serves it. */
export interface BacklashSteps {
  /** Along x. */
  readonly x: number
  /** Along y. */
  readonly y: number
  /** Along z. */
  readonly z: number
}

/** `backlash_steps`' value, if it reads as one. */
export function backlashStepsOf(value: unknown): BacklashSteps | undefined {
  if (!isObject(value)) return undefined
  const { x, y, z } = value
  if (!Number.isInteger(x) || !Number.isInteger(y) || !Number.isInteger(z)) return undefined
  return { x: x as number, y: y as number, z: z as number }
}

/** The compensation `measured` gives, along x and y, z's kept as it is `now`. */
export function compensation(measured: MeasuredBacklash, now: BacklashSteps): BacklashSteps {
  return { x: measured.x.steps, y: measured.y.steps, z: now.z }
}

/** Whether the stage compensates now as `measured` gives. */
export function applied(measured: MeasuredBacklash, now: BacklashSteps): boolean {
  return now.x === measured.x.steps && now.y === measured.y.steps
}

/** A share, as a sentence says it: `1.7 %`. */
export function percent(share: number, digits = 1): string {
  return `${formatNumber(share * 100, digits)} %`
}
