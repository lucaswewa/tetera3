// The live image's preferences, after microscope's: read from this browser's storage, each that
// can't be read taking its default; kept at once as they change, and read back by the next visit;
// and still chosen, for the visit, in a browser that keeps nothing.
import { createPinia, setActivePinia } from 'pinia'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { nextTick } from 'vue'
import {
  DEFAULT_PREFERENCES,
  PREFERENCES_KEY,
  readPreferences,
  useLiveImagePreferences,
} from './preferences'

beforeEach(() => {
  localStorage.clear()
  setActivePinia(createPinia())
})
afterEach(() => {
  localStorage.clear()
  vi.restoreAllMocks()
})

describe('the preferences kept', () => {
  it('are the stream on and the image fitted, before any is chosen', () => {
    expect(DEFAULT_PREFERENCES).toEqual({ streamOff: false, fit: 'fit' })
    expect(readPreferences(null)).toEqual(DEFAULT_PREFERENCES)
    expect(readPreferences(undefined)).toEqual(DEFAULT_PREFERENCES)
  })

  it('are read as they were kept', () => {
    expect(readPreferences('{"streamOff":true,"fit":"fill"}')).toEqual({
      streamOff: true,
      fit: 'fill',
    })
  })

  it('take their defaults where they can’t be read', () => {
    for (const kept of ['', 'not JSON', '[]', '3', '"fill"', 'null']) {
      expect(readPreferences(kept), kept).toEqual(DEFAULT_PREFERENCES)
    }
    expect(readPreferences('{"streamOff":"yes","fit":"stretch"}')).toEqual(DEFAULT_PREFERENCES)
    expect(readPreferences('{"fit":"fill"}'), 'each on its own').toEqual({
      streamOff: false,
      fit: 'fill',
    })
  })
})

describe('the preferences’ store', () => {
  it('starts from what this browser kept', () => {
    localStorage.setItem(PREFERENCES_KEY, '{"streamOff":true,"fit":"fill"}')
    const preferences = useLiveImagePreferences()
    expect([preferences.streamOff, preferences.fit]).toEqual([true, 'fill'])
  })

  it('keeps each change at once, for the next visit', async () => {
    const preferences = useLiveImagePreferences()
    preferences.streamOff = true
    await nextTick()
    expect(JSON.parse(localStorage.getItem(PREFERENCES_KEY) ?? 'null')).toEqual({
      streamOff: true,
      fit: 'fit',
    })
    preferences.fit = 'fill'
    await nextTick()
    setActivePinia(createPinia())
    const next = useLiveImagePreferences()
    expect([next.streamOff, next.fit]).toEqual([true, 'fill'])
  })

  it('still has the choice for this visit in a browser that keeps nothing', async () => {
    vi.spyOn(Storage.prototype, 'getItem').mockImplementation(() => {
      throw new DOMException('The operation is insecure.', 'SecurityError')
    })
    vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new DOMException('The quota has been exceeded.', 'QuotaExceededError')
    })
    const preferences = useLiveImagePreferences()
    expect(preferences.streamOff).toBe(false)
    preferences.streamOff = true
    await nextTick()
    expect(preferences.streamOff).toBe(true)
  })
})
