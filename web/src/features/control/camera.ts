/**
 * The camera's part of the Control tab (P1.26): which of the elements of the panel the camera
 * serves, `manual_camera_settings` (P1.17), the tab draws. The panel describes the exposure, the
 * gain and the mode, with the ranges and steps of the camera's mode; the tab takes the exposure's
 * and the gain's, wherever they are in its groups, and leaves the rest to Settings (P1.28).
 */
import { isKnown, thingOf, type Element, type GroupElement } from '../../server-ui'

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
