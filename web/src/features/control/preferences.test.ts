// The Control tab's preferences, after microscope's test of its navigation's: Tetera's first steps
// before any is chosen; kept at once in this browser, and read back by the next visit; what can't
// be a step, or an inversion, read as its default; the steps signed by the inversions; and still
// chosen, for the visit, in a browser that keeps nothing.
import { createPinia, setActivePinia } from 'pinia'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { nextTick } from 'vue'
import {
  CONTROL_PREFERENCES_KEY,
  DEFAULT_CONTROL_PREFERENCES,
  STEP_LIMITS,
  isStep,
  readControlPreferences,
  useControlPreferences,
} from './preferences'

beforeEach(() => {
  localStorage.clear()
  setActivePinia(createPinia())
})
afterEach(() => {
  vi.unstubAllGlobals()
  localStorage.clear()
  vi.restoreAllMocks()
})

const kept = () => JSON.parse(localStorage.getItem(CONTROL_PREFERENCES_KEY) ?? 'null') as unknown

describe('the preferences kept', () => {
  it('are 100 µm in x and y and 5 µm in z, none inverted, before any is chosen', () => {
    expect(DEFAULT_CONTROL_PREFERENCES).toEqual({
      steps: { x: 100, y: 100, z: 5 },
      invert: { x: false, y: false, z: false },
    })
    expect(readControlPreferences(null)).toEqual(DEFAULT_CONTROL_PREFERENCES)
  })

  it('are read as they were kept, each that can’t be read taking its default', () => {
    expect(
      readControlPreferences('{"steps":{"x":20,"y":0.5,"z":1},"invert":{"x":true,"z":true}}'),
    ).toEqual({ steps: { x: 20, y: 0.5, z: 1 }, invert: { x: true, y: false, z: true } })
    const nonsense = { steps: { x: -5, y: 'far', z: 20_000 }, invert: { x: 'yes', y: 1 } }
    expect(readControlPreferences(JSON.stringify(nonsense))).toEqual(DEFAULT_CONTROL_PREFERENCES)
    for (const text of ['', 'not JSON', '[]', '3', 'null', '{"steps":[1,2,3]}']) {
      expect(readControlPreferences(text), text).toEqual(DEFAULT_CONTROL_PREFERENCES)
    }
  })

  it('take a step only within its limits', () => {
    expect([STEP_LIMITS.min, 1, STEP_LIMITS.max].every(isStep)).toBe(true)
    expect([0, 0.09, 10_001, Number.NaN, Infinity, '5', null].some(isStep)).toBe(false)
  })
})

describe('the preferences’ store', () => {
  it('signs the steps by the inversions, and keeps each change at once', async () => {
    const preferences = useControlPreferences()
    expect(preferences.signedSteps()).toEqual({ x: 100, y: 100, z: 5 })
    preferences.steps.z = 2
    preferences.invert.y = true
    await nextTick()
    expect(preferences.signedSteps()).toEqual({ x: 100, y: -100, z: 2 })
    expect(kept()).toEqual({
      steps: { x: 100, y: 100, z: 2 },
      invert: { x: false, y: true, z: false },
    })

    setActivePinia(createPinia())
    expect(useControlPreferences().signedSteps()).toEqual({ x: 100, y: -100, z: 2 })
  })

  it('moves by a step’s default where what was set can’t be a step', () => {
    const preferences = useControlPreferences()
    preferences.steps.x = Number.NaN
    preferences.steps.y = -3
    preferences.invert.x = true
    expect(preferences.signedSteps()).toEqual({ x: -100, y: 100, z: 5 })
  })

  it('still has the choice for this visit in a browser that keeps nothing', async () => {
    // The storage itself, not Storage's prototype: happy-dom keeps the methods once they are used.
    const refusing = {
      getItem: vi.fn(() => {
        throw new DOMException('The operation is insecure.', 'SecurityError')
      }),
      setItem: vi.fn(() => {
        throw new DOMException('The quota has been exceeded.', 'QuotaExceededError')
      }),
    }
    vi.stubGlobal('localStorage', refusing)
    const preferences = useControlPreferences()
    expect(preferences.signedSteps()).toEqual({ x: 100, y: 100, z: 5 })
    preferences.steps.x = 10
    await nextTick()
    expect(preferences.signedSteps()).toEqual({ x: 10, y: 100, z: 5 })
    expect([refusing.getItem, refusing.setItem].map((f) => f.mock.calls.length)).toEqual([1, 1])
  })
})
