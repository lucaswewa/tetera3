<script setup lang="ts">
// A `progress` (ADR-0011): the browser's own bar, its property's value out of `max`, 1 unless
// set, held between 0 and `max`; beside it, how far in words: a percentage of 1, or `12 of 40`.
// Until its value is known, the bar is indeterminate, and says so. New: microscope had none.
import { computed, useId } from 'vue'
import { formatNumber } from '../ui/number'
import BrokenView from './BrokenView.vue'
import { useBound } from './bound'
import type { ProgressElement } from './types'

const props = defineProps<{ element: ProgressElement; own: string }>()
const { value, broken, problem } = useBound(props.element, props.own, {
  broken: props.element.broken,
})
const labelId = useId()

const max = computed(() => {
  const given = props.element.max
  return given !== undefined && given !== null && given > 0 ? given : 1
})
const amount = computed(() => {
  const now = value.value
  if (typeof now !== 'number' || !Number.isFinite(now)) return undefined
  return Math.min(Math.max(now, 0), max.value)
})
const words = computed(() => {
  const now = amount.value
  if (now === undefined) return problem.value ?? 'Not known yet'
  if (max.value === 1) return `${Math.round(now * 100)}%`
  return `${formatNumber(now)} of ${formatNumber(max.value)}`
})
</script>

<template>
  <BrokenView v-if="broken !== undefined" :label="element.label" :why="broken" />
  <div v-else class="progress">
    <span :id="labelId" class="label">{{ element.label }}</span>
    <div class="row">
      <progress
        v-if="amount !== undefined"
        class="bar"
        :aria-labelledby="labelId"
        :value="amount"
        :max="max"
      />
      <progress v-else class="bar" :aria-labelledby="labelId" />
      <span class="amount">{{ words }}</span>
    </div>
  </div>
</template>

<style scoped>
.progress {
  display: grid;
  gap: var(--space-1);
  min-width: 0;
}

.label {
  font-weight: var(--weight-semibold);
}

.row {
  display: flex;
  align-items: center;
  gap: var(--space-2);
}

.bar {
  flex: 1;
  min-width: 0;
  accent-color: var(--accent-fill);
}

.amount {
  flex: none;
  color: var(--text-muted);
  font-size: var(--font-size-small);
  font-variant-numeric: tabular-nums;
}
</style>
