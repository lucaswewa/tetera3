/**
 * What a panel's elements say (ADR-0011): a property's value in words, with its unit and decimal
 * places; an action's output, for a button that says it; and which links a panel may make.
 */
import { formatNumber } from '../ui/number'

/**
 * Whether `href` is an `http` or `https` URL with a host, and no space or control character:
 * `tetera-ui-api`'s rule for a span's link, checked again here before the app makes one.
 */
export function isWebLink(href: string): boolean {
  const at = href.indexOf('://')
  if (at < 0) return false
  const scheme = href.slice(0, at).toLowerCase()
  const host = href.slice(at + 3).split(/[/?#]/)[0] ?? ''
  const clean = !/[\s\p{Cc}]/u.test(href)
  return (scheme === 'http' || scheme === 'https') && clean && host !== ''
}

/** How a value is shown: its unit, and the decimal places of each number. */
export interface Shown {
  readonly unit?: string | null | undefined
  readonly decimals?: number | null | undefined
}

/** A number with its decimal places, if given, and its unit, if any. */
function number(value: number, { unit, decimals }: Shown): string {
  const places = decimals === undefined || decimals === null ? undefined : Math.min(decimals, 20)
  const text = places === undefined ? formatNumber(value) : value.toFixed(places)
  return unit === undefined || unit === null || unit === '' ? text : `${text} ${unit}`
}

/**
 * `value` in words: a number with its unit; yes or no; text as it is; none for `null`. An
 * object's members, and a list's items, each so, as a stage's position is `x: 10 µm, y: 20 µm`;
 * what is nested deeper, as JSON.
 */
export function formatValue(value: unknown, shown: Shown = {}): string {
  const one = (item: unknown, deep: boolean): string => {
    if (typeof item === 'number') return number(item, shown)
    if (typeof item === 'boolean') return item ? 'Yes' : 'No'
    if (typeof item === 'string') return item
    if (item === null || item === undefined) return 'None'
    if (deep) return JSON.stringify(item)
    if (Array.isArray(item)) return item.map((each) => one(each, true)).join(', ')
    return Object.entries(item as Record<string, unknown>)
      .map(([key, each]) => `${key}: ${one(each, true)}`)
      .join(', ')
  }
  return one(value, false)
}

/** An action's output in words: its text, its message if it has one, or its JSON. */
export function outputWords(output: unknown): string {
  if (typeof output === 'string') return output
  const message = (output as { message?: unknown } | null)?.message
  if (typeof message === 'string') return message
  return output === undefined || output === null ? 'Done.' : JSON.stringify(output)
}
