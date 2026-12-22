<script setup lang="ts">
// A tab's icon in the rail (P1.11), drawn as `src/ui/Icon.vue` draws the registry's, large, in
// the text's colour. It says nothing to a screen reader: the tab's label names the tab.
import type { Drawing } from '../ui/icons'

defineProps<{ drawing: Drawing }>()
</script>

<template>
  <svg
    class="tab-icon"
    :viewBox="drawing.viewBox"
    fill="currentColor"
    focusable="false"
    aria-hidden="true"
  >
    <path v-for="(d, i) in drawing.paths" :key="i" :d="d" />
  </svg>
</template>

<style scoped>
.tab-icon {
  flex: none;
  width: var(--icon-large);
  height: var(--icon-large);
}
</style>
