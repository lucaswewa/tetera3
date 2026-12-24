<script setup lang="ts">
// A level's icon (P1.21), in its colour, drawn as P0.03's Icon draws the registry's (ADR-0007).
// It says nothing to a screen reader: the level's word is always beside it.
import { computed } from 'vue'
import { LOOKS, type Shown } from './levels'

const props = withDefaults(defineProps<{ level: Shown; large?: boolean }>(), { large: false })

const look = computed(() => LOOKS[props.level])
</script>

<template>
  <svg
    class="level-icon"
    :class="{ large }"
    :data-level="level"
    :style="{ color: look.colour }"
    :viewBox="look.drawing.viewBox"
    fill="currentColor"
    focusable="false"
    aria-hidden="true"
  >
    <path v-for="(d, i) in look.drawing.paths" :key="i" :d="d" />
  </svg>
</template>

<style scoped>
.level-icon {
  flex: none;
  width: var(--icon);
  height: var(--icon);
}

.level-icon.large {
  width: var(--icon-large);
  height: var(--icon-large);
}
</style>
