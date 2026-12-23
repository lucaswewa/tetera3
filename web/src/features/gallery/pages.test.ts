// The Gallery's pages (P1.27): how many there are, what the page says it shows, and which pages
// its list names, with a gap for those it leaves out.
import { describe, expect, it } from 'vitest'
import { PER_PAGE, pageCount, pageList, showing } from './pages'

describe('the pages', () => {
  it('are as many as the cards fill, one at least', () => {
    expect(PER_PAGE).toEqual([18, 25])
    expect(pageCount(0, 18)).toBe(1)
    expect(pageCount(1, 18)).toBe(1)
    expect(pageCount(18, 18)).toBe(1)
    expect(pageCount(19, 18)).toBe(2)
    expect(pageCount(50, 25)).toBe(2)
    expect(pageCount(51, 25)).toBe(3)
  })

  it('say what is shown, and nothing when nothing is', () => {
    expect(showing(0, 18, 21)).toBe('Showing 1–18 of 21')
    expect(showing(18, 3, 21)).toBe('Showing 19–21 of 21')
    expect(showing(0, 1, 1)).toBe('Showing 1–1 of 1')
    expect(showing(0, 0, 0)).toBe('')
    expect(showing(36, 0, 21)).toBe('')
  })

  it('list the first and the last, and those beside the current, with gaps', () => {
    expect(pageList(1, 1)).toEqual([1])
    expect(pageList(1, 2)).toEqual([1, 2])
    expect(pageList(2, 3)).toEqual([1, 2, 3])
    expect(pageList(1, 10)).toEqual([1, 2, 'gap', 10])
    expect(pageList(5, 10)).toEqual([1, 'gap', 4, 5, 6, 'gap', 10])
    expect(pageList(10, 10)).toEqual([1, 'gap', 9, 10])
    // A gap stands for two pages or more: one alone is listed in its place.
    expect(pageList(4, 10)).toEqual([1, 2, 3, 4, 5, 'gap', 10])
    expect(pageList(7, 10)).toEqual([1, 'gap', 6, 7, 8, 9, 10])
  })
})
