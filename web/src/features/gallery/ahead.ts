/**
 * Frames fetched ahead in the Gallery's viewer (P4.09): once a frame is shown, the next two are
 * fetched, so that stepping or playing on finds them in the browser's cache, where their routes
 * let it keep them, as a frame never changes once written (P1.19). Those no longer wanted, as the
 * viewer goes elsewhere in the frames or closes, are let go, their requests with them.
 */

/** How many frames after the one shown are fetched ahead. */
export const AHEAD = 2

/** Fetches frame `index`, all of it, unless `signal` lets it go first. */
export type FrameFetch = (index: number, signal: AbortSignal) => Promise<void>

/** A dataset's frames, `AHEAD` of them after the one shown, fetched ahead of their turn. */
export class FramesAhead {
  readonly #fetch: FrameFetch
  readonly #ahead: number
  /** Each frame asked for, by its number, while it is wanted. */
  readonly #asked = new Map<number, AbortController>()

  constructor(fetch: FrameFetch, ahead: number = AHEAD) {
    this.#fetch = fetch
    this.#ahead = ahead
  }

  /** The frames asked for and still wanted, by number, in the order they were asked. */
  get asked(): readonly number[] {
    return [...this.#asked.keys()]
  }

  /** Frame `index` of `count` is shown: the ones after it are fetched, and any others let go. */
  shown(index: number, count: number): void {
    const wanted = new Set<number>()
    for (let next = index + 1; next <= index + this.#ahead && next < count; next += 1) {
      wanted.add(next)
    }
    for (const [at, request] of this.#asked) {
      if (wanted.has(at)) continue
      request.abort()
      this.#asked.delete(at)
    }
    for (const at of wanted) {
      if (this.#asked.has(at)) continue
      const request = new AbortController()
      this.#asked.set(at, request)
      this.#fetch(at, request.signal).catch(() => {
        // Not had: asked again once it is wanted again. Drawn, it says why itself.
        if (this.#asked.get(at) === request) this.#asked.delete(at)
      })
    }
  }

  /** Lets every frame go, their requests with them. */
  close(): void {
    for (const request of this.#asked.values()) request.abort()
    this.#asked.clear()
  }
}
