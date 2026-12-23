// The live image's frame rate, as Tetera's preview client counted it: over the last two seconds,
// none with fewer than two frames, so that it falls to none once frames stop; and as it is shown.
import { describe, expect, it } from 'vitest'
import { FrameRate, RATE_WINDOW, formatRate } from './rate'

describe('the frame rate', () => {
  it('is the frames drawn a second, over those of the last two seconds', () => {
    const rate = new FrameRate()
    let last = 0
    for (let at = 0; at <= 900; at += 100) last = rate.drawn(at)
    expect(last).toBe(10)
    expect(rate.at(1_500)).toBe(10)
    // Faster now: four frames 25 ms apart, among the ten before.
    for (const at of [925, 950, 975, 1_000]) last = rate.drawn(at)
    expect(last).toBe(13)
  })

  it('is none with fewer than two frames', () => {
    const rate = new FrameRate()
    expect(rate.at(0)).toBe(0)
    expect(rate.drawn(10)).toBe(0)
    expect(rate.drawn(10), 'two frames at once take no time').toBe(0)
  })

  it('falls to none once frames stop, as they leave its window', () => {
    expect(RATE_WINDOW).toBe(2_000)
    const rate = new FrameRate()
    for (let at = 0; at <= 900; at += 100) rate.drawn(at)
    expect(rate.at(800 + RATE_WINDOW - 1), 'with two frames still in it').toBe(10)
    expect(rate.at(800 + RATE_WINDOW), 'with one').toBe(0)
    expect(rate.at(900 + RATE_WINDOW), 'with none').toBe(0)
  })

  it('forgets every frame when it is reset, for a new stream', () => {
    const rate = new FrameRate()
    for (let at = 0; at <= 900; at += 100) rate.drawn(at)
    rate.reset()
    expect(rate.at(1_000)).toBe(0)
    expect(rate.drawn(1_000)).toBe(0)
    expect(rate.drawn(1_050)).toBe(20)
  })
})

describe('a frame rate shown', () => {
  it('is to a tenth below ten, and whole from ten', () => {
    expect(formatRate(0)).toBe('0 fps')
    expect(formatRate(0.5)).toBe('0.5 fps')
    expect(formatRate(7.46)).toBe('7.5 fps')
    expect(formatRate(9.94)).toBe('9.9 fps')
    expect(formatRate(9.96)).toBe('10 fps')
    expect(formatRate(12.4)).toBe('12 fps')
    expect(formatRate(29.97)).toBe('30 fps')
  })
})
