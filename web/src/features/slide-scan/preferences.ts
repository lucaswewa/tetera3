/**
 * The Slide Scan tab's preferences (P4.07), kept in this browser between visits, as the live
 * image's are: the scan workflow chosen, and whether the live mosaic shows its tiles' outlines.
 */
import { defineStore } from 'pinia'
import { ref, watch } from 'vue'

/** Where the preferences are kept, in the browser's storage, as JSON. */
export const PREFERENCES_KEY = 'tetera.slide-scan'

/** What is kept. */
export interface SlideScanPreferences {
  /** The ID of the scan workflow chosen, if one has been. */
  readonly workflow?: string | undefined
  /** Whether the live mosaic outlines each tile and numbers its site. */
  readonly outlines: boolean
}

/** The preferences before any is chosen: no workflow yet, the outlines shown. */
export const DEFAULT_PREFERENCES: SlideScanPreferences = { outlines: true }

/** The preferences kept as `kept`: each one that can't be read takes its default. */
export function readPreferences(kept: string | null | undefined): SlideScanPreferences {
  let read: unknown
  try {
    read = JSON.parse(kept ?? 'null')
  } catch {
    read = null
  }
  const given = typeof read === 'object' && read !== null ? (read as Record<string, unknown>) : {}
  return {
    workflow: typeof given.workflow === 'string' ? given.workflow : undefined,
    outlines: typeof given.outlines === 'boolean' ? given.outlines : DEFAULT_PREFERENCES.outlines,
  }
}

function kept(): string | null {
  try {
    return localStorage.getItem(PREFERENCES_KEY)
  } catch {
    return null
  }
}

/** The Slide Scan tab's preferences: changed here, kept at once. */
export const useSlideScanPreferences = defineStore('slide-scan', () => {
  const first = readPreferences(kept())
  const workflow = ref<string | undefined>(first.workflow)
  const outlines = ref(first.outlines)
  watch([workflow, outlines], ([chosen, outlined]) => {
    try {
      localStorage.setItem(
        PREFERENCES_KEY,
        JSON.stringify({ workflow: chosen, outlines: outlined }),
      )
    } catch {
      // A browser that keeps nothing still has the choice, for this visit.
    }
  })
  return { workflow, outlines }
})
