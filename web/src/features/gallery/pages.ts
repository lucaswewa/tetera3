/**
 * The Gallery's pages (P1.27): the gallery lists its datasets a page at a time, the newest first,
 * with how many there are in all (P1.19), as microscope's Gallery showed 18 or 25 cards to a page.
 */

/** The cards a page may hold, as microscope's Gallery offered them. */
export const PER_PAGE = [18, 25] as const

/** How many cards a page holds. */
export type PerPage = (typeof PER_PAGE)[number]

/** How many pages `total` cards fill, `perPage` to a page: one at least, empty or not. */
export function pageCount(total: number, perPage: number): number {
  return Math.max(1, Math.ceil(total / perPage))
}

/** What the page says it shows: `Showing 19–21 of 21`, or nothing when there is nothing. */
export function showing(offset: number, shown: number, total: number): string {
  if (shown === 0 || total === 0) return ''
  return `Showing ${offset + 1}–${offset + shown} of ${total}`
}

/** A page's button, or a gap between the pages listed. */
export type PageItem = number | 'gap'

/**
 * The pages listed, for `current` of `count`: the first and the last, and those next to the
 * current, with a gap where pages are left out. A gap stands for two pages or more: one page alone
 * is listed in its place.
 */
export function pageList(current: number, count: number): PageItem[] {
  const listed = new Set([1, count, current - 1, current, current + 1])
  const pages = [...listed].filter((page) => page >= 1 && page <= count).sort((a, b) => a - b)
  const items: PageItem[] = []
  for (const page of pages) {
    const before = items.at(-1)
    if (typeof before === 'number' && page - before === 2) items.push(before + 1)
    else if (typeof before === 'number' && page - before > 2) items.push('gap')
    items.push(page)
  }
  return items
}
