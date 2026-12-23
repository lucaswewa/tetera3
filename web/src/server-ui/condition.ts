/**
 * Conditions (ADR-0011): when an element shows. `tetera-ui-api`'s `Condition::holds` is the
 * reference, and this decides as it does: a property whose value isn't known yet reads as
 * `null`, and numbers compare by value, so `1` is `1.0`. A condition of a shape this app doesn't
 * know holds, so a newer service's element still shows.
 */
import type { Binding, Condition } from './types'

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

/** Whether two JSON values are the same: numbers by value, an object's members in any order. */
export function same(a: unknown, b: unknown): boolean {
  if (typeof a === 'number' && typeof b === 'number') return a === b
  if (Array.isArray(a) || Array.isArray(b)) {
    return (
      Array.isArray(a) &&
      Array.isArray(b) &&
      a.length === b.length &&
      a.every((item, n) => same(item, b[n]))
    )
  }
  if (isRecord(a) && isRecord(b)) {
    const keys = Object.keys(a)
    return (
      keys.length === Object.keys(b).length &&
      keys.every((key) => Object.hasOwn(b, key) && same(a[key], b[key]))
    )
  }
  // `undefined` is no JSON value: it reads as `null`, as a value not known yet does.
  return (a ?? null) === (b ?? null)
}

/** The binding a condition tests, as it is written: the Thing, if named, and the property. */
function bindingOf(test: unknown): Binding | undefined {
  if (!isRecord(test) || typeof test.property !== 'string') return undefined
  const thing = typeof test.thing === 'string' ? test.thing : undefined
  return thing === undefined ? { property: test.property } : { thing, property: test.property }
}

/**
 * Whether `condition` holds, where `value` gives each property's value: `null` if it isn't
 * known.
 */
export function holds(condition: Condition, value: (binding: Binding) => unknown): boolean {
  const c = condition as Record<string, unknown>
  if ('equals' in c) {
    const bind = bindingOf(c.equals)
    if (bind === undefined) return true
    return same(value(bind), (c.equals as { value?: unknown }).value)
  }
  if ('one_of' in c) {
    const bind = bindingOf(c.one_of)
    const values = (c.one_of as { values?: unknown }).values
    if (bind === undefined || !Array.isArray(values)) return true
    const now = value(bind)
    return values.some((v) => same(now, v))
  }
  if (Array.isArray(c.all)) return (c.all as Condition[]).every((one) => holds(one, value))
  if (Array.isArray(c.any)) return (c.any as Condition[]).some((one) => holds(one, value))
  if (isRecord(c.not)) return !holds(c.not as Condition, value)
  return true
}

/** The properties `condition` reads, each once, in the order it first reads them. */
export function reads(condition: Condition): Binding[] {
  const found: Binding[] = []
  const each = (c: unknown): void => {
    if (!isRecord(c)) return
    for (const test of [c.equals, c.one_of]) {
      const bind = bindingOf(test)
      const seen = found.some((b) => b.thing === bind?.thing && b.property === bind?.property)
      if (bind !== undefined && !seen) found.push(bind)
    }
    for (const many of [c.all, c.any]) if (Array.isArray(many)) many.forEach(each)
    each(c.not)
  }
  each(condition)
  return found
}
