// Reading the gallery again as it changes (P1.27): a burst of changes is one read, after the wait;
// a change during a read is read once more after it; a read made for another reason takes the
// changes waiting; and nothing is read once it is disposed, nor after a read that failed until
// the next change.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { REREAD_EVERY, Rereader } from './reread'

beforeEach(() => {
  vi.useFakeTimers()
})

afterEach(() => {
  vi.useRealTimers()
})

/** A read that takes `takes` ms, or fails if told. */
function reads(takes = 0) {
  const made: number[] = []
  let failing = false
  const read = vi.fn(async () => {
    made.push(Date.now())
    if (takes > 0) await new Promise((resolve) => setTimeout(resolve, takes))
    if (failing) throw new Error('no answer')
  })
  return { read, made, fail: (now: boolean) => (failing = now) }
}

describe('reading again', () => {
  it('reads once for a burst of changes, after the wait', async () => {
    const { read } = reads()
    const rereader = new Rereader(read)
    rereader.changed()
    await vi.advanceTimersByTimeAsync(100)
    rereader.changed()
    rereader.changed()
    expect(rereader.waiting).toBe(true)
    await vi.advanceTimersByTimeAsync(REREAD_EVERY - 101)
    expect(read).not.toHaveBeenCalled()
    await vi.advanceTimersByTimeAsync(1)
    expect(read).toHaveBeenCalledTimes(1)
    expect(rereader.waiting).toBe(false)
    await vi.advanceTimersByTimeAsync(5 * REREAD_EVERY)
    expect(read).toHaveBeenCalledTimes(1)
  })

  it('reads once more after a read that a change came during', async () => {
    const { read } = reads(300)
    const rereader = new Rereader(read)
    rereader.changed()
    await vi.advanceTimersByTimeAsync(REREAD_EVERY)
    expect(read).toHaveBeenCalledTimes(1)
    // During the read: it isn't read again until the read is done, and then after the wait.
    rereader.changed()
    rereader.changed()
    await vi.advanceTimersByTimeAsync(299)
    expect(read).toHaveBeenCalledTimes(1)
    await vi.advanceTimersByTimeAsync(1 + REREAD_EVERY - 1)
    expect(read).toHaveBeenCalledTimes(1)
    await vi.advanceTimersByTimeAsync(1)
    expect(read).toHaveBeenCalledTimes(2)
    await vi.advanceTimersByTimeAsync(5 * REREAD_EVERY)
    expect(read).toHaveBeenCalledTimes(2)
  })

  it('takes the changes waiting when it is read for another reason', async () => {
    const { read } = reads()
    const rereader = new Rereader(read)
    rereader.changed()
    rereader.cancel()
    expect(rereader.waiting).toBe(false)
    await vi.advanceTimersByTimeAsync(5 * REREAD_EVERY)
    expect(read).not.toHaveBeenCalled()
  })

  it('reads at the next change after a read that failed, and nothing once disposed', async () => {
    const { read, fail } = reads()
    const rereader = new Rereader(read, 50)
    fail(true)
    rereader.changed()
    await vi.advanceTimersByTimeAsync(50)
    expect(read).toHaveBeenCalledTimes(1)
    await vi.advanceTimersByTimeAsync(500)
    expect(read).toHaveBeenCalledTimes(1)
    fail(false)
    rereader.changed()
    await vi.advanceTimersByTimeAsync(50)
    expect(read).toHaveBeenCalledTimes(2)
    rereader.changed()
    rereader.dispose()
    rereader.changed()
    await vi.advanceTimersByTimeAsync(500)
    expect(read).toHaveBeenCalledTimes(2)
  })
})
