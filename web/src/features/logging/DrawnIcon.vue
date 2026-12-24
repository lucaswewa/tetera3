<script setup lang="ts">
// One of the tab's own icons (icons.ts), drawn inline in the text's colour, as P0.03's Icon
// draws the registry's (ADR-0007): beside text it says nothing to a screen reader.
import type { Drawing } from '../../ui/icons'

defineProps<{ drawing: Drawing }>()
</script>

<template>
  <svg
    class="drawn"
    :viewBox="drawing.viewBox"
    fill="currentColor"
    focusable="false"
    aria-hidden="true"
  >
    <path v-for="(d, i) in drawing.paths" :key="i" :d="d" />
  </svg>
</template>

<style scoped>
.drawn {
  flex: none;
  width: var(--icon);
  height: var(--icon);
}
</style>
