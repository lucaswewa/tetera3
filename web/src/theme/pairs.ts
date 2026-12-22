// The pairs the tokens allow (ADR-0007): which colour may be written or drawn on which. A
// test measures each from tokens.css, in both schemes with every accent, by WCAG 2.2's
// contrast ratio. A pair that isn't listed isn't promised.

/** Text is read: 4.5 to 1 (1.4.3), large or not. A line marks a control: 3 to 1 (1.4.11). */
export type Kind = 'text' | 'line'

export interface Pair {
  /** What is written or drawn. */
  readonly fore: string
  /** What it is on. */
  readonly back: string
  readonly kind: Kind
}

/** The least contrast each kind of pair needs. */
export const LEAST: Readonly<Record<Kind, number>> = { text: 4.5, line: 3 }

/** Every surface a control or text may sit on. */
export const SURFACES = [
  '--surface-page',
  '--surface-pane',
  '--surface-rail',
  '--surface-raised',
  '--surface-field',
  '--surface-open',
  '--surface-hover',
] as const

/** Where a page's own content sits, and what floats on it. */
const PLAIN = ['--surface-page', '--surface-pane', '--surface-raised', '--surface-field']

const on = (fores: readonly string[], backs: readonly string[], kind: Kind): Pair[] =>
  fores.flatMap((fore) => backs.map((back) => ({ fore, back, kind })))

export const PAIRS: readonly Pair[] = [
  // Text and quieter text, on every surface.
  ...on(['--text', '--text-muted'], SURFACES, 'text'),
  // What is chosen in a list, and the selection, on the tint.
  ...on(['--text', '--accent-text'], ['--accent-tint'], 'text'),
  ...on(['--text-on-tooltip'], ['--surface-tooltip'], 'text'),
  ...on(['--text-title'], [...PLAIN, '--surface-rail'], 'text'),
  // A primary button and the chosen tab: the fill, under the pointer and held down.
  ...on(
    ['--accent-on-fill'],
    ['--accent-fill', '--accent-fill-hover', '--accent-fill-active'],
    'text',
  ),
  // A link, an outlined button, a chosen item.
  ...on(['--accent-text'], [...PLAIN, '--surface-rail'], 'text'),
  // A button that deletes or shuts down. Not under the pointer's grey, in light 4.4.
  ...on(['--danger'], PLAIN, 'text'),
  // The connection's dot, a notice's stripe and its icon; the Status Indicator's icon, on the
  // rail and under the pointer there.
  ...on(['--success', '--warning', '--danger'], PLAIN, 'line'),
  ...on(['--success', '--warning', '--danger'], ['--surface-rail', '--surface-hover'], 'line'),
  // A field's border, on what a field sits on. Not on the greys, 2.6 to 3.0 in light.
  ...on(['--line-field'], PLAIN, 'line'),
  // The focus ring, on every surface.
  ...on(['--focus-colour'], SURFACES, 'line'),
  // The histogram's lines, on its panel.
  ...on(['--channel-red', '--channel-green', '--channel-blue'], ['--surface-raised'], 'line'),
]
