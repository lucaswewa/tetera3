<script setup lang="ts">
// A panel (ADR-0011), drawn from the top, in a column: each element by its kind, its bindings
// to the Thing `own` unless they name another. Its groups' headings start at `level`. A button
// that changes the panel asks for it to be read again (`refresh`). Ported from microscope's
// ServerInterface.vue.
import ElementView from './ElementView.vue'
import { keyOf, type Panel } from './types'

withDefaults(defineProps<{ panel: Panel; own: string; level?: number }>(), { level: 3 })
const emit = defineEmits<{ refresh: [] }>()
</script>

<template>
  <div class="panel">
    <ElementView
      v-for="(element, n) in panel.elements"
      :key="keyOf(element, n)"
      :element="element"
      :own="own"
      :level="level"
      @refresh="emit('refresh')"
    />
  </div>
</template>

<style scoped>
.panel {
  display: flex;
  flex-direction: column;
  gap: var(--space-3);
  min-width: 0;
}
</style>
