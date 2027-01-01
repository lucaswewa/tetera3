// Frames fetched ahead (P4.09): once a frame is shown, the next two, none past the last; each
// asked for once while it is wanted; those no longer wanted let go, their requests with them; and
// one not had asked for again once it is wanted again.
import { describe, expect, it } from 'vitest'
import { until } from '../../ui/testing'
import { AHEAD, FramesAhead } from './ahead'

/** Frames fetched ahead by hand: each fetch held until answered, or failed. */
function fetching() {
  const asked: { index: number; signal: AbortSignal; answer: () => void; fail: () => void }[] = []
  const ahead = new FramesAhead(
    (index, signal) =>
      new Promise<void>((answer, fail) =>
        asked.push({ index, signal, answer, fail: () => fail(new Error('not had')) }),
      ),
  )
  return { ahead, asked, numbers: () => asked.map((one) => one.index) }
}

describe('frames fetched ahead', () => {
  it('fetches the next two once a frame is shown, none past the last', () => {
    expect(AHEAD).toBe(2)
    const { ahead, numbers } = fetching()
    ahead.shown(0, 5)
    expect(numbers()).toEqual([1, 2])
    expect(ahead.asked).toEqual([1, 2])
    // Shown again, or the next: only what isn't asked for yet.
    ahead.shown(0, 5)
    ahead.shown(1, 5)
    expect(numbers()).toEqual([1, 2, 3])
    ahead.shown(3, 5)
    expect(numbers()).toEqual([1, 2, 3, 4])
    ahead.shown(4, 5)
    expect(ahead.asked).toEqual([])
  })

  it('lets go those no longer wanted, and all of them as it closes', () => {
    const { ahead, asked } = fetching()
    ahead.shown(0, 10)
    // Far on: the two it fetched let go, the next two asked for.
    ahead.shown(6, 10)
    expect(asked.map((one) => [one.index, one.signal.aborted])).toEqual([
      [1, true],
      [2, true],
      [7, false],
      [8, false],
    ])
    ahead.close()
    expect(asked.every((one) => one.signal.aborted)).toBe(true)
    expect(ahead.asked).toEqual([])
  })

  it('asks again for a frame it didn’t have, once it is wanted again', async () => {
    const { ahead, asked, numbers } = fetching()
    ahead.shown(0, 5)
    asked[0]?.fail()
    await until(() => expect(ahead.asked).toEqual([2]))
    asked[1]?.answer()
    ahead.shown(0, 5)
    expect(numbers()).toEqual([1, 2, 1])
  })
})
