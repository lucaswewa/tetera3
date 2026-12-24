/**
 * The Gallery's preferences, kept in this browser between visits, as the live image's are
 * (P1.20): whether the cards show their details or their thumbnails only, how many a page holds,
 * whether the sidebar is shown, and the card types the filter hides. The page shown is this
 * visit's alone.
 */
import { defineStore } from 'pinia'
import { ref, watch } from 'vue'
import { PER_PAGE, type PerPage } from './pages'

/** Where the preferences are kept, in the browser's storage, as JSON. */
export const PREFERENCES_KEY = 'tetera.gallery'

/** What is kept. */
export interface GalleryPreferences {
  /** The cards show their thumbnails, names and times only. */
  readonly thumbnailsOnly: boolean
  /** How many cards a page holds. */
  readonly perPage: PerPage
  /** The sidebar, with the filter, is shown. */
  readonly sidebar: boolean
  /** The card types the filter hides, by name: a type not seen before is shown. */
  readonly hidden: readonly string[]
}

/** The preferences before any is chosen: details, 18 to a page, the sidebar shown, all shown. */
export const DEFAULT_PREFERENCES: GalleryPreferences = {
  thumbnailsOnly: false,
  perPage: 18,
  sidebar: true,
  hidden: [],
}

/** The preferences kept as `kept`: each one that can't be read takes its default. */
export function readPreferences(kept: string | null | undefined): GalleryPreferences {
  let read: unknown
  try {
    read = JSON.parse(kept ?? 'null')
  } catch {
    read = null
  }
  const given = typeof read === 'object' && read !== null ? (read as Record<string, unknown>) : {}
  const flag = (name: 'thumbnailsOnly' | 'sidebar') => {
    const value = given[name]
    return typeof value === 'boolean' ? value : DEFAULT_PREFERENCES[name]
  }
  const hidden = Array.isArray(given.hidden)
    ? given.hidden.filter((name): name is string => typeof name === 'string')
    : DEFAULT_PREFERENCES.hidden
  return {
    thumbnailsOnly: flag('thumbnailsOnly'),
    perPage: PER_PAGE.find((count) => count === given.perPage) ?? DEFAULT_PREFERENCES.perPage,
    sidebar: flag('sidebar'),
    hidden: [...new Set(hidden)],
  }
}

function kept(): string | null {
  try {
    return localStorage.getItem(PREFERENCES_KEY)
  } catch {
    return null
  }
}

/** The Gallery's preferences: changed here, kept at once. */
export const useGalleryPreferences = defineStore('gallery', () => {
  const first = readPreferences(kept())
  const thumbnailsOnly = ref(first.thumbnailsOnly)
  const perPage = ref<PerPage>(first.perPage)
  const sidebar = ref(first.sidebar)
  const hidden = ref<readonly string[]>(first.hidden)
  watch([thumbnailsOnly, perPage, sidebar, hidden], () => {
    const now: GalleryPreferences = {
      thumbnailsOnly: thumbnailsOnly.value,
      perPage: perPage.value,
      sidebar: sidebar.value,
      hidden: hidden.value,
    }
    try {
      localStorage.setItem(PREFERENCES_KEY, JSON.stringify(now))
    } catch {
      // A browser that keeps nothing still has the choice, for this visit.
    }
  })

  /** Shows the datasets of the card types `names`, or hides them. */
  function show(names: readonly string[], shown: boolean): void {
    const others = hidden.value.filter((other) => !names.includes(other))
    hidden.value = shown ? others : [...others, ...names]
  }

  return { thumbnailsOnly, perPage, sidebar, hidden, show }
})
