<script setup lang="ts">
// One of the Gallery's own icons (icons.ts), drawn inline in the text's colour, as P0.03's Icon
// draws the registry's (ADR-0007): beside text it says nothing to a screen reader.
import type { Drawing } from '../../ui/icons'

withDefaults(defineProps<{ drawing: Drawing; large?: boolean }>(), { large: false })
</script>

<template>
  <svg
    class="icon"
    :class="{ large }"
    :viewBox="drawing.viewBox"
    fill="currentColor"
    focusable="false"
    aria-hidden="true"
  >
    <path v-for="(d, i) in drawing.paths" :key="i" :d="d" />
  </svg>
</template>

<style scoped>
.icon {
  flex: none;
  width: var(--icon);
  height: var(--icon);
}

.icon.large {
  width: var(--icon-large);
  height: var(--icon-large);
}
</style>
