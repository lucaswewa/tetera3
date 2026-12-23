/**
 * A number of seconds as hours, minutes and seconds, for a `number` entered as `duration_hms`
 * (ADR-0011). Ported from microscope's `web/src/server-ui/duration.ts`, with the words added.
 */

/** A number of seconds, as whole hours and minutes, and the seconds left. */
export interface Duration {
  readonly hours: number
  readonly minutes: number
  readonly seconds: number
}

/** `total` seconds as hours, minutes and seconds. */
export function splitDuration(total: number): Duration {
  const hours = Math.floor(total / 3600)
  const minutes = Math.floor((total - hours * 3600) / 60)
  // Rounded, so that 0.1 + 0.2 seconds doesn't show as 0.30000000000000004.
  const seconds = Math.round((total - hours * 3600 - minutes * 60) * 1e6) / 1e6
  return { hours, minutes, seconds }
}

/** The number of seconds in `duration`. */
export function joinDuration({ hours, minutes, seconds }: Duration): number {
  return Math.round((hours * 3600 + minutes * 60 + seconds) * 1e6) / 1e6
}

/** `total` seconds in words, as `1 h 2 min 5.5 s`: the parts that aren't 0, or `0 s`. */
export function durationWords(total: number): string {
  const { hours, minutes, seconds } = splitDuration(total)
  const parts = [
    hours > 0 ? `${hours} h` : '',
    minutes > 0 ? `${minutes} min` : '',
    seconds > 0 ? `${seconds} s` : '',
  ].filter((part) => part !== '')
  return parts.length === 0 ? '0 s' : parts.join(' ')
}
