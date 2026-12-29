/**
 * The camera's part of the Control tab (P1.26): which of the elements of the panel the camera
 * serves, `manual_camera_settings` (P1.17), the tab draws. The panel describes the exposure, the
 * gain and the mode, with the ranges and steps of the camera's mode; the tab takes the exposure's
 * and the gain's, wherever they are in its groups, and leaves the rest to Settings (P1.28). It
 * shows each to the camera's step (P3.10).
 */
import {
  isKnown,
  thingOf,
  type Element,
  type GroupElement,
  type IntegerElement,
  type NumberElement,
} from '../../server-ui'

/** The camera's Thing. */
export const CAMERA = 'camera'

/** The panel the camera serves of its exposure, gain and mode. */
export const MANUAL = 'manual_camera_settings'

/** The camera's properties the tab draws, as its panel describes them. */
export const DRAWN: readonly string[] = ['exposure', 'gain']

/** The event the camera tells as its configuration changes: its panel may have too. */
export const CONFIGURED = 'configured'

/**
 * The event the camera tells as a vendor feature is set: one can change what the camera can do,
 * and so the ranges its panel gives (ADR-0038).
 */
export const FEATURE_SET = 'feature_set'

/**
 * The elements of `elements`, and of the groups among them, bound to one of `properties` of the
 * Thing `own`, in their order.
 */
export function picked(
  elements: readonly Element[],
  own: string,
  properties: readonly string[],
): Element[] {
  return elements.flatMap((element) => {
    if (element.kind === 'group') return picked((element as GroupElement).elements, own, properties)
    if (!isKnown(element)) return []
    const bound = element as { readonly thing?: string | null; readonly property?: unknown }
    const property = bound.property
    return typeof property === 'string' &&
      properties.includes(property) &&
      thingOf(bound.thing, own) === own
      ? [element]
      : []
  })
}

/** The most decimals a value is shown to: as many as a number keeps. */
const MOST_DECIMALS = 15

/**
 * How many decimals a step of `step` is written with: 6 for the Alvium's exposure steps of
 * 0.013495 ms, none for a whole step. Undefined for no step, or one that isn't a length.
 */
export function decimalsOf(step: number | null | undefined): number | undefined {
  if (step === null || step === undefined || !Number.isFinite(step) || step <= 0) return undefined
  // To ten significant digits, so that a step read as 0.1 + 0.2 counts as written.
  const [digits = '', exponent = '0'] = Number(step.toPrecision(10)).toExponential().split('e')
  const places = (digits.split('.')[1] ?? '').length - Number(exponent)
  return Math.min(Math.max(places, 0), MOST_DECIMALS)
}

/**
 * `value` as the tab shows it, on steps of `step`: to the step's decimals, so that the camera's
 * 10.000036999999999 ms on steps of 0.013495 ms is 10.000037. As it is, with no step.
 */
export function toStep(value: number, step: number | null | undefined): number {
  const decimals = decimalsOf(step)
  if (decimals === undefined || !Number.isFinite(value)) return value
  return Number(value.toFixed(decimals))
}

/**
 * Whether `element` is a number the tab draws itself, shown to its step: one that isn't broken,
 * nor entered as a duration.
 */
export function drawnToStep(element: Element): element is NumberElement | IntegerElement {
  if (element.kind !== 'number' && element.kind !== 'integer') return false
  const number = element as NumberElement | IntegerElement
  return number.broken !== true && !('input' in number && number.input === 'duration_hms')
}
