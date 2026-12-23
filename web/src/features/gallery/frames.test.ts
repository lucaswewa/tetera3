// A dataset's frames, for the viewer (P1.27): a page asked for once however many of its frames
// are wanted, one that came short asked for again, and one that failed forgotten.
import { describe, expect, it, vi } from 'vitest'
import type { FrameItem } from './cards'
import { FRAMES_PAGE, FrameIndex } from './frames'

const item = (index: number) =>
  ({ frame: { index }, raw: `frames/${index}`, preview: null }) as unknown as FrameItem

describe('a dataset’s frames', () => {
  it('are asked for a page at a time, once each', async () => {
    const load = vi.fn(async (from: number, count: number) =>
      Array.from({ length: count }, (_, i) => item(from + i)),
    )
    const frames = new FrameIndex(load)
    const [a, b] = await Promise.all([frames.item(3), frames.item(7)])
    expect([a?.raw, b?.raw]).toEqual(['frames/3', 'frames/7'])
    expect(load).toHaveBeenCalledTimes(1)
    expect(load).toHaveBeenCalledWith(0, FRAMES_PAGE)
    expect((await frames.item(FRAMES_PAGE + 1))?.raw).toBe(`frames/${FRAMES_PAGE + 1}`)
    expect(load).toHaveBeenLastCalledWith(FRAMES_PAGE, FRAMES_PAGE)
    await frames.item(0)
    expect(load).toHaveBeenCalledTimes(2)
  })

  it('asks again for a page that came short, as one being written does', async () => {
    let written = 2
    const load = vi.fn(async (from: number) =>
      Array.from({ length: Math.max(0, written - from) }, (_, i) => item(from + i)),
    )
    const frames = new FrameIndex(load)
    expect(await frames.item(1)).toBeDefined()
    expect(await frames.item(4)).toBeUndefined()
    written = 5
    expect((await frames.item(4))?.raw).toBe('frames/4')
    expect(load).toHaveBeenCalledTimes(3)
  })

  it('throws why a page failed, and asks again for the next frame wanted', async () => {
    let failing = true
    const load = vi.fn(async (from: number) => {
      if (failing) throw new Error('no answer')
      return [item(from)]
    })
    const frames = new FrameIndex(load)
    await expect(frames.item(0)).rejects.toThrow('no answer')
    failing = false
    expect((await frames.item(0))?.raw).toBe('frames/0')
    expect(load).toHaveBeenCalledTimes(2)
  })
})
