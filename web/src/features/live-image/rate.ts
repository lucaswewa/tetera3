/**
 * The live image's frame rate: frames drawn a second, over the frames of the last two seconds,
 * as Tetera's preview client counted them (its `web/src/api/preview/client.ts`). It reads 0 with
 * fewer than two frames in that time, so it falls to 0 once frames stop coming.
 */

/** How far back the rate looks, ms. */
export const RATE_WINDOW = 2_000

/** The frames drawn lately, and their rate. */
export class FrameRate {
  #times: number[] = []

  /** A frame drawn at `at`, ms on the page's clock: the rate then. */
  drawn(at: number): number {
    this.#times = [...this.#times.filter((time) => at - time < RATE_WINDOW), at]
    return this.at(at)
  }

  /** The rate at `now`, ms on the page's clock. */
  at(now: number): number {
    const recent = this.#times.filter((time) => now - time < RATE_WINDOW)
    const first = recent[0]
    const last = recent[recent.length - 1]
    if (first === undefined || last === undefined || last <= first) return 0
    return ((recent.length - 1) * 1_000) / (last - first)
  }

  /** Forgets every frame: a new stream's rate starts again. */
  reset(): void {
    this.#times = []
  }
}

/** A rate as the live image shows it: `12 fps`, to a tenth below ten, as `7.5 fps`. */
export function formatRate(rate: number): string {
  if (rate === 0) return '0 fps'
  return `${rate < 9.95 ? rate.toFixed(1) : Math.round(rate)} fps`
}
