<script setup lang="ts">
// The app's frame (P1.11), after microscope's: the rail, then the tab the route names, with a
// warning above it while the window is too narrow and the connection's banner while the
// microscope doesn't answer. The shortcuts' registry is made here, for the rail, the `?` dialog
// and every tab to add to. The window is named after the tab. After a change of tab, the focus
// follows it if it was on the rail's tab, and goes to the new tab if it went with the old one; a
// button, first for Tab, skips the rail. The calibration wizard is mounted here once, over every
// tab (P3.09).
import { computed, inject, ref, watch, watchEffect } from 'vue'
import { RouterView, useRoute } from 'vue-router'
import { CalibrationWizard } from '../features/calibration-wizard'
import Notice from '../ui/Notice.vue'
import AppRail from './AppRail.vue'
import ConnectionBanner from './ConnectionBanner.vue'
import { provideShortcuts } from './shortcuts'
import ShortcutsDialog from './ShortcutsDialog.vue'
import { STATUS_INDICATOR } from './status'
import { tabNamed } from './tabs'

provideShortcuts()

const route = useRoute()
const tab = computed(() => tabNamed(route.name))
const status = inject(STATUS_INDICATOR, undefined)
const help = ref(false)
const rail = ref<HTMLElement>()
const main = ref<HTMLElement>()

watchEffect(() => {
  document.title = tab.value === undefined ? 'Tetera' : `${tab.value.label} – Tetera`
})

// From the router's start, which has no name, the page is opening: the focus is left alone.
watch(
  () => route.name,
  (_, before) => {
    if (before === undefined) return
    const focused = document.activeElement
    if (focused === null || focused === document.body) {
      main.value?.focus()
    } else if (focused.matches('a[data-tab]') && tab.value !== undefined) {
      rail.value?.querySelector<HTMLElement>(`a[data-tab="${tab.value.id}"]`)?.focus()
    }
  },
  { flush: 'post' },
)
</script>

<template>
  <div class="shell">
    <button type="button" class="skip" @click="main?.focus()">Skip to the tab</button>
    <div ref="rail" class="rail-place">
      <AppRail :current="tab?.id" :status="status" />
    </div>
    <ShortcutsDialog v-model:open="help" />
    <CalibrationWizard />
    <main ref="main" class="main" tabindex="-1" :aria-label="tab?.label">
      <div class="narrow" role="note">
        <Notice tone="warning" title="This window is too narrow">
          Tetera is laid out for a wide window: some controls may not fit until it is wider.
        </Notice>
      </div>
      <ConnectionBanner />
      <div class="view"><RouterView /></div>
    </main>
  </div>
</template>

<style scoped>
.shell {
  display: grid;
  grid-template-columns: 5.25rem minmax(0, 1fr);
  block-size: 100vh;
}

.rail-place {
  display: grid;
  min-block-size: 0;
}

.main {
  display: flex;
  flex-direction: column;
  min-block-size: 0;
  min-inline-size: 0;
}

/* The focus is given to the tab as it changes, to be read from: no ring for that. */
.main:focus {
  outline: none;
}

/* The tab, scrolling within its place. */
.view {
  flex: 1;
  min-block-size: 0;
  overflow: auto;
}

.narrow {
  display: none;
  padding: var(--space-2) var(--space-4) 0;
}

@media (width < 56.25rem) {
  .narrow {
    display: block;
  }
}

/* Shown only while it has the focus. */
.skip {
  position: absolute;
  inset-block-start: var(--space-2);
  inset-inline-start: var(--space-2);
  z-index: 1;
  min-block-size: var(--control);
  padding: 0 var(--space-3);
  border: var(--hairline) solid var(--line-field);
  border-radius: var(--radius-control);
  background: var(--surface-raised);
  color: var(--accent-text);
  font-weight: var(--weight-semibold);
}

.skip:not(:focus) {
  inline-size: 1px;
  block-size: 1px;
  min-block-size: 0;
  padding: 0;
  overflow: hidden;
  clip-path: inset(50%);
  white-space: nowrap;
}
</style>
