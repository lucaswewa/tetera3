/**
 * Panels that the service describes, drawn in the app (P1.12, ADR-0011): a Thing's own panel,
 * which it serves as `settings_ui`, or any panel with the Thing its bindings default to, as the
 * `panels` Thing's entries give them. Each element is bound through P1.10's client: kept up as
 * its property changes, written once its changes stop, refused with the service's reason.
 */
export { default as PanelView } from './PanelView.vue'
export { default as StreamView } from './StreamView.vue'
export { default as ThingPanel } from './ThingPanel.vue'
export { DEBOUNCE, lacking, useBound, useShows, type Bound, type BoundOptions } from './bound'
export { holds, reads, same } from './condition'
export { formatValue, isWebLink, outputWords } from './format'
export { CAMERA, PREVIEW, STREAMS, streamOf, type StreamAt } from './stream'
export {
  FIELDS,
  KINDS,
  SETTINGS_UI,
  isKnown,
  keyOf,
  readPanel,
  thingOf,
  type Binding,
  type ButtonElement,
  type Choice,
  type Condition,
  type Element,
  type Field,
  type GroupElement,
  type HelpElement,
  type IntegerElement,
  type Kind,
  type KnownElement,
  type NumberElement,
  type Panel,
  type ProgressElement,
  type RichText,
  type SelectElement,
  type SliderElement,
  type Span,
  type StreamElement,
  type Success,
  type TextElement,
  type ToggleElement,
  type UnknownElement,
  type ValueElement,
} from './types'
export { settled } from './writes'
