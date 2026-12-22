<script setup lang="ts">
// An icon from the registry, drawn inline in the text's colour (ADR-0007). Beside text it says
// nothing to a screen reader; alone, it is given a label and is an image with that name
// (WAI-ARIA 1.2).
import { computed } from 'vue'
import { ICONS, type IconName } from './icons'

const props = withDefaults(defineProps<{ name: IconName; label?: string; large?: boolean }>(), {
  label: undefined,
  large: false,
})

const drawing = computed(() => ICONS[props.name])
</script>

<template>
  <svg
    class="icon"
    :class="{ large }"
    :viewBox="drawing.viewBox"
    fill="currentColor"
    focusable="false"
    :role="label === undefined ? undefined : 'img'"
    :aria-label="label"
    :aria-hidden="label === undefined ? 'true' : undefined"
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
