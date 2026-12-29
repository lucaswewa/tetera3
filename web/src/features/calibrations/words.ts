/**
 * How the calibrations' parts write what was measured: numbers as the app writes them, grouped
 * and with a minus sign, a value that rounds to nothing as 0; lengths in µm, counts of steps,
 * and moments as the reader's clock shows them.
 */

/** The locale numbers are written in, as Settings writes them elsewhere. */
const NUMBERS = 'en-GB'

/** `value` to `digits` decimals, grouped, with a minus sign: one that rounds to 0 is 0. */
export function formatNumber(value: number, digits = 1): string {
  if (!Number.isFinite(value)) return '—'
  const rounded = Number(value.toFixed(digits))
  const shown = (rounded === 0 ? 0 : rounded).toLocaleString(NUMBERS, {
    minimumFractionDigits: digits,
    maximumFractionDigits: digits,
  })
  return shown.replace(/^-/, '−')
}

/** `value` µm, to `digits` decimals. */
export function micrometres(value: number, digits = 1): string {
  return `${formatNumber(value, digits)} µm`
}

/** `count` of a thing, its name singular or plural: `1 step`, `5,107 steps`. */
export function counted(count: number, one: string, many = `${one}s`): string {
  const shown = count.toLocaleString(NUMBERS).replace(/^-/, '−')
  return `${shown} ${Math.abs(count) === 1 ? one : many}`
}

/** `count` steps of the stage. */
export function steps(count: number): string {
  return counted(count, 'step')
}

/** How a moment is written: the browser's own locale and zone, unless a test fixes them. */
export interface TimeFormat {
  /** The locale. */
  readonly locale?: string | undefined
  /** The time zone. */
  readonly timeZone?: string | undefined
}

/** A moment in RFC 3339, as the reader's clock shows it, or as given if it isn't one. */
export function formatTime(moment: string, { locale, timeZone }: TimeFormat = {}): string {
  const date = new Date(moment)
  if (Number.isNaN(date.getTime())) return moment
  return new Intl.DateTimeFormat(locale, {
    dateStyle: 'medium',
    timeStyle: 'medium',
    timeZone,
  }).format(date)
}

/** A failure's words, without the kind of error that leads them, as `invalid_argument: …`. */
export function why(message: string): string {
  const said = message.replace(/^[a-z_]+: /, '')
  return said.charAt(0).toUpperCase() + said.slice(1)
}

/** A list of parts as a sentence says them: `a`, `a and b`, `a, b and c`. */
export function listed(parts: readonly string[]): string {
  if (parts.length <= 1) return parts[0] ?? ''
  return `${parts.slice(0, -1).join(', ')} and ${parts.at(-1)}`
}
