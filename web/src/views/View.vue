<script setup lang="ts">
// The View tab (P1.20), after microscope's `web/src/views/ViewPage.vue`: the live image over the
// whole window, and at its top right two buttons, to fill the window with the image or fit the
// image in it, and to turn the stream off or on. Each button's icon and name are what it does
// next, as the theme's switch's are. Both choices are kept between visits.
import { computed } from 'vue'
import { ImageButton, LIVE_ICONS, LiveImage, useLiveImagePreferences } from '../features/live-image'

defineOptions({ name: 'ViewTab' })

const preferences = useLiveImagePreferences()
const filled = computed(() => preferences.fit === 'fill')
</script>

<template>
  <section class="view-tab" aria-labelledby="view-tab-title">
    <h1 id="view-tab-title" class="visually-hidden">View</h1>
    <LiveImage :fit="preferences.fit" />
    <div class="tools">
      <ImageButton
        :drawing="filled ? LIVE_ICONS.fit : LIVE_ICONS.fill"
        :label="filled ? 'Fit the image in the window' : 'Fill the window with the image'"
        @click="preferences.fit = filled ? 'fit' : 'fill'"
      />
      <ImageButton
        :drawing="preferences.streamOff ? LIVE_ICONS.on : LIVE_ICONS.off"
        :label="preferences.streamOff ? 'Turn the live image on' : 'Turn the live image off'"
        @click="preferences.streamOff = !preferences.streamOff"
      />
    </div>
  </section>
</template>

<style scoped>
.view-tab {
  position: relative;
  block-size: 100%;
  overflow: hidden;
}

/* Over the image, at its top right, on what is raised. */
.tools {
  position: absolute;
  inset-block-start: var(--space-3);
  inset-inline-end: var(--space-3);
  display: flex;
  gap: var(--space-1);
  padding: var(--space-1);
  border-radius: var(--radius-raised);
  background: var(--surface-raised);
  box-shadow: var(--shadow-float);
}
</style>
