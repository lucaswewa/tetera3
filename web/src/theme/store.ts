// The look as a store (ADR-0007): the theme and the accent the reader chose, kept in the
// browser's storage, applied to the root, and the scheme in use, for what the app draws itself.
// index.html applied the kept look before the first paint; the store reads it again.
import { defineStore } from 'pinia'
import { computed, ref, watch } from 'vue'
import { applyLook, LOOK_KEY, readLook, type Accent, type Scheme, type Theme } from './theme'

const DARK = '(prefers-color-scheme: dark)'

function kept(): string | undefined {
  try {
    return localStorage.getItem(LOOK_KEY) ?? undefined
  } catch {
    return undefined
  }
}

export const useLook = defineStore('look', () => {
  const first = readLook(kept())
  const theme = ref<Theme>(first.theme)
  const accent = ref<Accent>(first.accent)

  // The computer's scheme, followed as it changes.
  const query = typeof matchMedia === 'function' ? matchMedia(DARK) : undefined
  const computerDark = ref(query?.matches ?? false)
  query?.addEventListener('change', (event) => (computerDark.value = event.matches))

  /** The scheme in use: the one named, or the computer's. */
  const scheme = computed<Scheme>(() =>
    theme.value === 'system' ? (computerDark.value ? 'dark' : 'light') : theme.value,
  )

  watch(
    [theme, accent],
    ([nowTheme, nowAccent]) => {
      const look = { theme: nowTheme, accent: nowAccent }
      applyLook(document.documentElement, look)
      try {
        localStorage.setItem(LOOK_KEY, JSON.stringify(look))
      } catch {
        // A browser that keeps nothing still shows the look chosen, for this visit.
      }
    },
    { immediate: true },
  )

  return { theme, accent, scheme }
})
