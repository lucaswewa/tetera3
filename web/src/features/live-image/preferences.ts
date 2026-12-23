/**
 * The live image's preferences, kept in this browser between visits, as the look is (ADR-0007),
 * after microscope's `web/src/live/preferences.ts`: whether the stream is turned off, to spare the
 * network or the computer, and how the View tab lays its image in the window. Settings' Display
 * (P1.28) turns the stream off or on through this store too.
 */
import { defineStore } from 'pinia'
import { ref, watch } from 'vue'
import { FITS, type Fit } from './fit'

/** Where the preferences are kept, in the browser's storage, as JSON. */
export const PREFERENCES_KEY = 'tetera.live-image'

/** What is kept. */
export interface LiveImagePreferences {
  /** The stream turned off: no live image is asked for, in any tab. */
  readonly streamOff: boolean
  /** How the View tab lays its image in the window. */
  readonly fit: Fit
}

/** The preferences before any is chosen: the stream on, the image fitted. */
export const DEFAULT_PREFERENCES: LiveImagePreferences = { streamOff: false, fit: 'fit' }

/** The preferences kept as `kept`: each one that can't be read takes its default. */
export function readPreferences(kept: string | null | undefined): LiveImagePreferences {
  let read: unknown
  try {
    read = JSON.parse(kept ?? 'null')
  } catch {
    read = null
  }
  const given = typeof read === 'object' && read !== null ? (read as Record<string, unknown>) : {}
  return {
    streamOff:
      typeof given.streamOff === 'boolean' ? given.streamOff : DEFAULT_PREFERENCES.streamOff,
    fit: FITS.find((fit) => fit === given.fit) ?? DEFAULT_PREFERENCES.fit,
  }
}

function kept(): string | null {
  try {
    return localStorage.getItem(PREFERENCES_KEY)
  } catch {
    return null
  }
}

/** The live image's preferences: changed here, kept at once. */
export const useLiveImagePreferences = defineStore('live-image', () => {
  const first = readPreferences(kept())
  const streamOff = ref(first.streamOff)
  const fit = ref<Fit>(first.fit)
  watch([streamOff, fit], ([off, laid]) => {
    try {
      localStorage.setItem(PREFERENCES_KEY, JSON.stringify({ streamOff: off, fit: laid }))
    } catch {
      // A browser that keeps nothing still has the choice, for this visit.
    }
  })
  return { streamOff, fit }
})
