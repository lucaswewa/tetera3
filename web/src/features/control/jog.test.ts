// The jog controller, ported from microscope's test of it: a tap moves a step and is let finish; a
// press held keeps moving, renewed, and stops as it is released; presses combine, and a press of
// what is held is ignored; and everything is released at once, as when the window loses the focus.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { FOCUS_DOWN, FOCUS_UP, JOG_INTERVAL_MS, JogController, LEFT, PAD, RIGHT, UP } from './jog'
import type { Axes } from './jog'

beforeEach(() => vi.useFakeTimers())
afterEach(() => vi.useRealTimers())

/** A controller with steps of 100, 100 and 5 µm, and what it sends and tells. */
function controller() {
  const sent: (Axes | 'stop')[] = []
  const held: boolean[] = []
  const jog = new JogController({
    jog: (by) => sent.push(by),
    stop: () => sent.push('stop'),
    steps: () => ({ x: 100, y: 100, z: 5 }),
    held: (holding) => held.push(holding),
  })
  return { jog, sent, held }
}

describe('the jog controller', () => {
  it('moves one step for a tap, and lets it finish', () => {
    const { jog, sent } = controller()
    jog.press('ArrowUp', UP)
    vi.advanceTimersByTime(100)
    jog.release('ArrowUp')
    vi.advanceTimersByTime(1_000)
    expect(sent).toEqual([{ x: 0, y: -100, z: 0 }])
  })

  it('keeps moving while held, renewing the jog, and stops on release', () => {
    const { jog, sent } = controller()
    jog.press('pad:z-up', FOCUS_UP)
    vi.advanceTimersByTime(950)
    jog.release('pad:z-up')
    vi.advanceTimersByTime(1_000)
    const ahead = { x: 0, y: 0, z: 25 }
    expect(sent).toEqual([{ x: 0, y: 0, z: 5 }, ahead, ahead, ahead, 'stop'])
  })

  it('combines presses, and follows what is still held', () => {
    const { jog, sent } = controller()
    jog.press('ArrowUp', UP)
    jog.press('ArrowRight', RIGHT)
    vi.advanceTimersByTime(JOG_INTERVAL_MS)
    jog.release('ArrowUp')
    jog.release('ArrowRight')
    expect(sent).toEqual([
      { x: 0, y: -100, z: 0 },
      { x: 100, y: -100, z: 0 },
      { x: 500, y: -500, z: 0 },
      { x: 500, y: 0, z: 0 },
      'stop',
    ])
  })

  it('aims again at once as a press joins a held jog, and never doubles a direction', () => {
    const { jog, sent } = controller()
    jog.press('ArrowRight', RIGHT)
    vi.advanceTimersByTime(JOG_INTERVAL_MS)
    jog.press('pad:right', PAD.right)
    jog.press('ArrowUp', UP)
    expect(sent).toEqual([
      { x: 100, y: 0, z: 0 },
      { x: 500, y: 0, z: 0 },
      { x: 500, y: 0, z: 0 },
      { x: 500, y: -500, z: 0 },
    ])
  })

  it('ignores a held key’s repeats, and opposite presses cancel out', () => {
    const { jog, sent } = controller()
    jog.press('ArrowRight', RIGHT)
    jog.press('ArrowRight', RIGHT)
    jog.press('ArrowLeft', LEFT)
    jog.release('ArrowLeft')
    jog.release('ArrowRight')
    jog.release('ArrowDown') // never pressed
    vi.advanceTimersByTime(1_000)
    expect(sent).toEqual([{ x: 100, y: 0, z: 0 }])
  })

  it('releases everything at once, as when the window loses the focus', () => {
    const { jog, sent } = controller()
    jog.press('ArrowUp', UP)
    jog.press('PageDown', FOCUS_DOWN)
    vi.advanceTimersByTime(JOG_INTERVAL_MS)
    jog.releaseAll()
    jog.releaseAll()
    vi.advanceTimersByTime(1_000)
    expect(sent.at(-1)).toBe('stop')
    expect(sent.filter((one) => one === 'stop')).toHaveLength(1)
  })

  it('tells when something comes to be held, and when nothing is any longer', () => {
    const { jog, held } = controller()
    expect(jog.holding).toBe(false)
    jog.press('ArrowUp', UP)
    jog.press('ArrowLeft', LEFT)
    expect(jog.holding).toBe(true)
    jog.release('ArrowUp')
    jog.release('ArrowLeft')
    jog.press('PageUp', FOCUS_UP)
    jog.releaseAll()
    expect(held).toEqual([true, false, true, false])
    expect(jog.holding).toBe(false)
  })

  it('moves the D-pad’s buttons as the image shows them: up is −y, focus up is +z', () => {
    expect(PAD).toEqual({
      up: { x: 0, y: -1, z: 0 },
      down: { x: 0, y: 1, z: 0 },
      left: { x: -1, y: 0, z: 0 },
      right: { x: 1, y: 0, z: 0 },
      'z-up': { x: 0, y: 0, z: 1 },
      'z-down': { x: 0, y: 0, z: -1 },
    })
  })
})
