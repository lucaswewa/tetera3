<script setup lang="ts">
// A `value` (ADR-0011): a property's value, read only, as a term and its definition, in words
// with its unit and decimal places (`formatValue`), and its help. Until it is known, it says
// so, or why it couldn't be read. After microscope's PropertyControl.vue, its read-only value.
import { computed } from 'vue'
import BrokenView from './BrokenView.vue'
import { useBound } from './bound'
import { formatValue } from './format'
import type { ValueElement } from './types'

const props = defineProps<{ element: ValueElement; own: string }>()
const { value, known, broken, problem } = useBound(props.element, props.own, {
  broken: props.element.broken,
})
const words = computed(() =>
  known.value
    ? formatValue(value.value, { unit: props.element.unit, decimals: props.element.decimals })
    : (problem.value ?? 'Not read yet'),
)
</script>

<template>
  <BrokenView v-if="broken !== undefined" :label="element.label" :why="broken" />
  <div v-else class="value">
    <dl>
      <dt class="label">{{ element.label }}</dt>
      <dd :class="{ unknown: !known }">{{ words }}</dd>
    </dl>
    <p v-if="element.help !== undefined && element.help !== null" class="hint">
      {{ element.help }}
    </p>
  </div>
</template>

<style scoped>
.value {
  display: grid;
  gap: var(--space-1);
  min-width: 0;
}

dl {
  display: grid;
  gap: var(--space-1);
}

.label {
  font-weight: var(--weight-semibold);
}

dd {
  overflow-wrap: anywhere;
  font-variant-numeric: tabular-nums;
}

.unknown,
.hint {
  color: var(--text-muted);
}

.hint {
  font-size: var(--font-size-small);
}
</style>
