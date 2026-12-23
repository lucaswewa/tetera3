// Playing a dataset's frames (P1.27), ported from microscope's `web/tests/unit/gallery/playback.spec.ts`:
// each frame shows for its seconds from when it is drawn, the playing stops at the end or starts
// again, and it follows a frame someone moves to. Its view draws each frame `load` ms after it is
// asked for, as one fetched would be.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { effectScope, nextTick, ref, watch } from 'vue'
import { SECONDS, usePlayback } from './playback'

let scope: ReturnType<typeof effectScope>

beforeEach(() => {
  vi.useFakeTimers()
  scope = effectScope()
})

afterEach(() => {
  scope.stop()
  vi.useRealTimers()
})

/** Playing `count` frames from `start`, with a view that draws each `load` ms after it's asked for. */
function playback(count: number, start = 0, load = 0) {
  const page = ref(start)
  const drawn: number[] = []
  const controls = scope.run(() => {
    const controls = usePlayback(page, () => count)
    watch(page, (asked) =>
      setTimeout(() => {
        drawn.push(asked)
        controls.shown(asked)
      }, load),
    )
    return controls
  })
  if (controls === undefined) throw new Error('the scope ran nothing')
  return { page, drawn, ...controls }
}

describe('playing the frames', () => {
  it('shows each frame for its seconds, from when it is drawn, and stops at the end', async () => {
    const { page, drawn, playing, seconds, play } = playback(3, 0, 300)
    seconds.value = 1
    play()
    expect(playing.value).toBe(true)
    await vi.advanceTimersByTimeAsync(999)
    expect(page.value).toBe(0)
    await vi.advanceTimersByTimeAsync(1)
    expect(page.value).toBe(1)
    // Its next second starts once it's drawn, 300 ms later.
    await vi.advanceTimersByTimeAsync(1299)
    expect(page.value).toBe(1)
    await vi.advanceTimersByTimeAsync(1)
    expect(page.value).toBe(2)
    await vi.advanceTimersByTimeAsync(5000)
    expect([page.value, playing.value, drawn]).toEqual([2, false, [1, 2]])
  })

  it('starts again from the first frame when the last is shown, or loops', async () => {
    const { page, playing, loop, play } = playback(3, 2)
    play()
    await nextTick()
    expect(page.value).toBe(0)
    await vi.advanceTimersByTimeAsync(2500)
    expect([page.value, playing.value]).toEqual([2, false])

    loop.value = true
    play()
    await vi.advanceTimersByTimeAsync(500)
    expect([page.value, playing.value]).toEqual([0, true])
  })

  it('pauses, and follows the frame someone moves to', async () => {
    const { page, playing, play, pause } = playback(5)
    play()
    await vi.advanceTimersByTimeAsync(500)
    expect(page.value).toBe(1)
    pause()
    await vi.advanceTimersByTimeAsync(5000)
    expect([page.value, playing.value]).toEqual([1, false])

    play()
    await vi.advanceTimersByTimeAsync(200)
    page.value = 3
    await vi.advanceTimersByTimeAsync(499)
    expect(page.value).toBe(3)
    await vi.advanceTimersByTimeAsync(1)
    expect(page.value).toBe(4)
  })

  it('shows each frame for half a second unless told, and stops when its scope ends', async () => {
    const { page, seconds, play } = playback(4)
    expect(seconds.value).toBe(SECONDS)
    play()
    await vi.advanceTimersByTimeAsync(SECONDS * 1000)
    expect(page.value).toBe(1)
    scope.stop()
    await vi.advanceTimersByTimeAsync(5000)
    expect(page.value).toBe(1)
  })
})
