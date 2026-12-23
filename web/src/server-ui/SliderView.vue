<script setup lang="ts">
// A `slider` (ADR-0011), on P0.03's Slider, with its unit, its help and the service's reason
// when it refuses. Dragged, or held by a key, it is written once it stops moving (`DEBOUNCE`);
// let go, or its key lifted, it is written at once. Its value shows beside it, and is said with
// its unit. Without a step it is as near continuous as a thousandth of its range. Until its
// value is read, it is disabled, as no place on it would be true.
import { computed } from 'vue'
import Field from '../ui/Field.vue'
import Slider from '../ui/Slider.vue'
import BrokenView from './BrokenView.vue'
import { useBound } from './bound'
import { formatValue } from './format'
import type { SliderElement } from './types'

const props = defineProps<{ element: SliderElement; own: string }>()
const { value, known, broken, problem, writable, change, flush } = useBound(
  props.element,
  props.own,
  { readBackMs: props.element.read_back_ms, broken: props.element.broken },
)

/** A step for a slider that has none: a power of ten, about a thousandth of the range. */
function fine(min: number, max: number): number {
  const range = max - min
  return range > 0 ? 10 ** Math.floor(Math.log10(range / 1000)) : 1
}

const number = computed(() => (typeof value.value === 'number' ? value.value : props.element.min))
const step = computed(() => props.element.step ?? fine(props.element.min, props.element.max))
const words = computed(() =>
  known.value && typeof value.value === 'number'
    ? formatValue(value.value, { unit: props.element.unit })
    : 'Not read yet',
)

/** The keys that move a slider. */
const MOVES = new Set([
  ...['ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown'],
  ...['PageUp', 'PageDown', 'Home', 'End'],
])

/** Whether a key that moves it is down: its changes are written once the key is lifted. */
let keyDown = false

function pressed(event: KeyboardEvent): void {
  if (MOVES.has(event.key)) keyDown = true
}

function changed(): void {
  if (!keyDown) flush()
}

function lifted(): void {
  keyDown = false
  flush()
}
</script>

<template>
  <BrokenView v-if="broken !== undefined" :label="element.label" :why="broken" />
  <Field v-else :label="element.label" :hint="element.help ?? undefined" :error="problem">
    <div class="row">
      <Slider
        :model-value="number"
        :min="element.min"
        :max="element.max"
        :step="step"
        :text="words"
        :disabled="!known"
        :readonly="!writable"
        @update:model-value="change"
        @change="changed"
        @keydown="pressed"
        @keyup="lifted"
        @blur="lifted"
      />
      <span class="amount" aria-hidden="true">{{ words }}</span>
    </div>
  </Field>
</template>

<style scoped>
.row {
  display: flex;
  align-items: center;
  gap: var(--space-2);
}

.amount {
  flex: none;
  min-width: 5rem;
  color: var(--text-muted);
  font-variant-numeric: tabular-nums;
  text-align: end;
}
</style>
