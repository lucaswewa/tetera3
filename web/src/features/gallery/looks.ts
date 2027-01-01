/**
 * A picture's looks in the Gallery's viewer (P4.09), as microscope's viewer had them: its
 * brightness, contrast and saturation, each from 0 to 200 %, 100 % being the picture as it is.
 * They change what the screen shows alone, as a CSS filter on what is drawn, and neither the
 * dataset nor a download. Each viewer opens with the picture as it is, and its reset puts it back.
 */

/** A picture's looks, each in per cent. */
export interface Looks {
  readonly brightness: number
  readonly contrast: number
  readonly saturation: number
}

/** The picture as it is. */
export const AS_IT_IS: Looks = { brightness: 100, contrast: 100, saturation: 100 }

/** The least each look can be, %. */
export const LEAST_LOOK = 0

/** The most each look can be, %. */
export const MOST_LOOK = 200

/** Each look, in the order the viewer offers them, by its label. */
export const LOOKS: readonly { readonly key: keyof Looks; readonly label: string }[] = [
  { key: 'brightness', label: 'Brightness' },
  { key: 'contrast', label: 'Contrast' },
  { key: 'saturation', label: 'Saturation' },
]

/** `value` as a look: a whole number of per cent, from the least to the most. */
export function lookOf(value: number): number {
  if (!Number.isFinite(value)) return 100
  return Math.min(Math.max(Math.round(value), LEAST_LOOK), MOST_LOOK)
}

/** Whether `looks` show the picture as it is. */
export function asItIs(looks: Looks): boolean {
  return (Object.keys(AS_IT_IS) as (keyof Looks)[]).every(
    (key) => lookOf(looks[key]) === AS_IT_IS[key],
  )
}

/**
 * `looks` as a CSS filter: `none` for the picture as it is, so that one is drawn exactly as
 * without looks, and its baselines hold.
 */
export function filterOf(looks: Looks): string {
  if (asItIs(looks)) return 'none'
  const [b, c, s] = [looks.brightness, looks.contrast, looks.saturation].map(lookOf)
  return `brightness(${b}%) contrast(${c}%) saturate(${s}%)`
}
