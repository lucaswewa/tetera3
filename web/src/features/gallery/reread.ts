/**
 * Reading the gallery again as it changes (P1.27). The `gallery` Thing tells each change to what
 * the store holds (P1.19), and a scan or a burst tells one for each frame: the page is read again
 * once a change has waited `REREAD_EVERY`, with every change meanwhile, and once more after a read
 * that a change came during, so the last change is always read.
 */

/** How long a change waits for the others of its burst before the page is read again, ms. */
export const REREAD_EVERY = 500

/** What reads the page again as changes come. */
export class Rereader {
  readonly #read: () => Promise<void>
  readonly #every: number
  #timer: ReturnType<typeof setTimeout> | undefined
  #reading = false
  #again = false
  #disposed = false

  /** Reads with `read`, a change waiting `every` ms. */
  constructor(read: () => Promise<void>, every = REREAD_EVERY) {
    this.#read = read
    this.#every = every
  }

  /** Whether a read waits to be made. */
  get waiting(): boolean {
    return this.#timer !== undefined || this.#again
  }

  /** Something changed: the page is read again, after the wait, or after the read on its way. */
  changed(): void {
    if (this.#disposed) return
    if (this.#reading) this.#again = true
    else this.#timer ??= setTimeout(() => void this.#run(), this.#every)
  }

  /** The page was read for another reason, as it is asked to: no change waits any more. */
  cancel(): void {
    clearTimeout(this.#timer)
    this.#timer = undefined
    this.#again = false
  }

  /** Nothing is read from now on. */
  dispose(): void {
    this.#disposed = true
    this.cancel()
  }

  async #run(): Promise<void> {
    this.#timer = undefined
    this.#reading = true
    try {
      await this.#read()
    } catch {
      // The read says why it failed; the next change reads again.
    } finally {
      this.#reading = false
    }
    if (this.#again) {
      this.#again = false
      this.changed()
    }
  }
}
