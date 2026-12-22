<script setup lang="ts">
// A slider (ADR-0007): the browser's own, its keys too, on the five props and its ends, its
// value as `v-model`, told as it moves. What it says of its value is `text`, where that is more than
// the number. The browser has no read-only slider: ours stays reached, and is put back as it was.
import { CONTROL_DEFAULTS, useControl, type ControlProps } from './control'

const props = withDefaults(
  defineProps<ControlProps & { min?: number; max: number; step?: number; text?: string }>(),
  { ...CONTROL_DEFAULTS, min: 0, step: 1, text: undefined },
)
const value = defineModel<number>({ required: true })
const control = useControl(props)

function moved(event: Event) {
  const input = event.target as HTMLInputElement
  if (props.readonly) input.value = String(value.value)
  else value.value = input.valueAsNumber
}
</script>

<template>
  <input
    :id="control.id.value"
    class="slider"
    type="range"
    :min="min"
    :max="max"
    :step="step"
    :value="value"
    :disabled="disabled"
    :aria-label="control.ariaLabel.value"
    :aria-describedby="control.describedBy.value"
    :aria-invalid="control.ariaInvalid.value"
    :aria-readonly="readonly ? 'true' : undefined"
    :aria-valuetext="text"
    @input="moved"
  />
</template>

<style scoped>
.slider {
  inline-size: 100%;
  min-inline-size: 0;
  block-size: var(--control);
  margin: 0;
  accent-color: var(--accent-fill);
  cursor: pointer;
}

.slider:disabled {
  cursor: not-allowed;
}
</style>
