/**
 * A dataset's frames, for the viewer (P1.27): where each frame's preview and raw pixels are, as
 * the `gallery` Thing's `frames` gives them, a page at a time (P1.19). A page is asked for once,
 * however many frames of it are wanted meanwhile; one that came short, as a dataset being written
 * gives, is asked for again for a frame it lacked.
 */
import type { FrameItem } from './cards'

/** How many frames are asked for at a time. */
export const FRAMES_PAGE = 100

/** Asks for `count` frames from `from`. */
export type FramesLoader = (from: number, count: number) => Promise<readonly FrameItem[]>

/** A dataset's frames, asked for a page at a time. */
export class FrameIndex {
  readonly #load: FramesLoader
  readonly #pages = new Map<number, Promise<readonly FrameItem[]>>()

  constructor(load: FramesLoader) {
    this.#load = load
  }

  /** Frame `index`'s entry, or none if the dataset has no such frame yet. */
  async item(index: number): Promise<FrameItem | undefined> {
    const from = Math.floor(index / FRAMES_PAGE) * FRAMES_PAGE
    let page = this.#pages.get(from)
    if (page !== undefined) {
      const found = await this.#find(page, index)
      if (found !== undefined) return found
      // Its page came short, or failed: it is asked for again.
      if (this.#pages.get(from) === page) this.#pages.delete(from)
    }
    page = this.#pages.get(from) ?? this.#ask(from)
    return this.#find(page, index, true)
  }

  #ask(from: number): Promise<readonly FrameItem[]> {
    const page = this.#load(from, FRAMES_PAGE)
    this.#pages.set(from, page)
    return page
  }

  async #find(
    page: Promise<readonly FrameItem[]>,
    index: number,
    last = false,
  ): Promise<FrameItem | undefined> {
    try {
      const items = await page
      return items.find((item) => item.frame.index === index)
    } catch (error) {
      if (last) throw error
      return undefined
    }
  }
}
