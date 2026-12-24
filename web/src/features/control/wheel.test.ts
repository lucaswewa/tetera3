// Focusing with the wheel, ported from microscope's test of it: notches counted in pixels, lines
// or pages; turns away from you focusing up, a step a notch, sent together; turns that cancel out
// sending nothing; and turns not yet sent forgotten as the tab is left.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { WHEEL_INTERVAL_MS, notches, wheelFocus } from './wheel'

beforeEach(() => vi.useFakeTimers())
afterEach(() => vi.useRealTimers())

const wheel = (deltaY: number, deltaMode = 0) =>
  new WheelEvent('wheel', { deltaY, deltaMode, cancelable: true })

describe('the wheel', () => {
  it('counts notches in pixels, lines or pages', () => {
    expect(notches(wheel(100))).toBe(1)
    expect(notches(wheel(-6, 1))).toBe(-2)
    expect(notches(wheel(1, 2))).toBe(1)
  })

  it('focuses up a step a notch turned away from you, sending the turns together', () => {
    const jogs: number[] = []
    const focus = wheelFocus(
      (z) => jogs.push(z),
      () => 5,
    )
    const event = wheel(-100)
    focus.onWheel(event)
    focus.onWheel(wheel(-200))
    expect(event.defaultPrevented).toBe(true)
    expect(jogs).toEqual([])
    vi.advanceTimersByTime(WHEEL_INTERVAL_MS)
    expect(jogs).toEqual([15])

    focus.onWheel(wheel(100))
    focus.onWheel(wheel(-100)) // turned back: nothing to send
    vi.advanceTimersByTime(WHEEL_INTERVAL_MS)
    expect(jogs).toEqual([15])
  })

  it('sends a fraction of a micrometre as it is, to the nanometre', () => {
    const jogs: number[] = []
    const focus = wheelFocus(
      (z) => jogs.push(z),
      () => 0.3,
    )
    focus.onWheel(wheel(33.3)) // a third of a notch, towards you
    vi.advanceTimersByTime(WHEEL_INTERVAL_MS)
    expect(jogs).toEqual([-0.1])
  })

  it('forgets the turns not yet sent once cancelled', () => {
    const jogs: number[] = []
    const focus = wheelFocus(
      (z) => jogs.push(z),
      () => 5,
    )
    focus.onWheel(wheel(-100))
    focus.cancel()
    vi.advanceTimersByTime(WHEEL_INTERVAL_MS)
    expect(jogs).toEqual([])
    focus.onWheel(wheel(-100))
    vi.advanceTimersByTime(WHEEL_INTERVAL_MS)
    expect(jogs).toEqual([5])
  })
})
