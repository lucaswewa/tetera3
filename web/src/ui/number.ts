// A number as `NumberField` reads it (ADR-0007): a point is the only decimal separator, the
// computer's locale isn't asked, and a value out of range is refused, never moved into it.

/** What may be typed: the ends, either or both; and whether only whole numbers, as a count. */
export interface Range {
  readonly min?: number | undefined
  readonly max?: number | undefined
  readonly whole?: boolean | undefined
}

/** Why a typed value was refused. */
export type Refusal =
  | { readonly reason: 'not-a-number' }
  | { readonly reason: 'comma' }
  | { readonly reason: 'not-whole' }
  | { readonly reason: 'below'; readonly min: number }
  | { readonly reason: 'above'; readonly max: number }

export type Reading =
  { readonly ok: true; readonly value: number } | { readonly ok: false; readonly refusal: Refusal }

const NUMBER = /^[+-]?(\d+(\.\d*)?|\.\d+)(e[+-]?\d+)?$/i

/** `text` read as a number in `range`, or why not. */
export function readNumber(text: string, range: Range = {}): Reading {
  const typed = text.trim()
  if (!NUMBER.test(typed)) {
    // A comma where a point would read: the reader is told which separator to use.
    const comma = typed.includes(',') && NUMBER.test(typed.replace(',', '.'))
    return { ok: false, refusal: { reason: comma ? 'comma' : 'not-a-number' } }
  }
  const value = Number(typed) + 0
  if (!Number.isFinite(value)) return { ok: false, refusal: { reason: 'not-a-number' } }
  if (range.whole === true && !Number.isInteger(value)) {
    return { ok: false, refusal: { reason: 'not-whole' } }
  }
  if (range.min !== undefined && value < range.min) {
    return { ok: false, refusal: { reason: 'below', min: range.min } }
  }
  if (range.max !== undefined && value > range.max) {
    return { ok: false, refusal: { reason: 'above', max: range.max } }
  }
  return { ok: true, value }
}

/**
 * `value` moved `steps` steps of `step`, kept to 15 significant digits so that tenths add up as
 * written (0.1 + 0.2 is 0.3), and stopped at the range's ends.
 */
export function stepNumber(value: number, steps: number, step: number, range: Range = {}): number {
  let next = Number((value + steps * step).toPrecision(15))
  if (range.min !== undefined) next = Math.max(next, range.min)
  if (range.max !== undefined) next = Math.min(next, range.max)
  return next
}

/** `value` as it is shown: with a point, whatever the computer's locale. */
export function formatNumber(value: number): string {
  return String(value)
}
