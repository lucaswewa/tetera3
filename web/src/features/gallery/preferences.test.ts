// The Gallery's preferences (P1.27): read back as they were kept, each one that can't be read
// taking its default; kept as they change; and a type shown or hidden by name.
import { createPinia, setActivePinia } from 'pinia'
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { nextTick } from 'vue'
import {
  DEFAULT_PREFERENCES,
  PREFERENCES_KEY,
  readPreferences,
  useGalleryPreferences,
} from './preferences'

beforeEach(() => {
  localStorage.clear()
  setActivePinia(createPinia())
})
afterEach(() => localStorage.clear())

describe('the Gallery’s preferences', () => {
  it('are read back as they were kept, each that can’t be read taking its default', () => {
    expect(readPreferences(null)).toEqual(DEFAULT_PREFERENCES)
    expect(readPreferences('not JSON')).toEqual(DEFAULT_PREFERENCES)
    expect(readPreferences('[1, 2]')).toEqual(DEFAULT_PREFERENCES)
    const kept = { thumbnailsOnly: true, perPage: 25, sidebar: false, hidden: ['scan', 'burst'] }
    expect(readPreferences(JSON.stringify(kept))).toEqual(kept)
    expect(
      readPreferences(
        JSON.stringify({ thumbnailsOnly: 'yes', perPage: 30, sidebar: 1, hidden: ['a', 2, 'a'] }),
      ),
    ).toEqual({ ...DEFAULT_PREFERENCES, hidden: ['a'] })
  })

  it('are kept as they change, and the next visit starts with them', async () => {
    const preferences = useGalleryPreferences()
    expect(preferences.perPage).toBe(18)
    preferences.perPage = 25
    preferences.thumbnailsOnly = true
    preferences.show(['scan'], false)
    preferences.show(['burst', 'tetera.burst'], false)
    preferences.show(['scan'], true)
    preferences.show(['capture', 'tetera.capture'], false)
    preferences.show(['tetera.capture', 'capture'], true)
    await nextTick()
    const kept = JSON.parse(localStorage.getItem(PREFERENCES_KEY) ?? 'null') as unknown
    const hidden = ['burst', 'tetera.burst']
    expect(kept).toEqual({ thumbnailsOnly: true, perPage: 25, sidebar: true, hidden })
    setActivePinia(createPinia())
    const next = useGalleryPreferences()
    expect([next.perPage, next.thumbnailsOnly, next.hidden]).toEqual([25, true, hidden])
  })
})
