<script setup lang="ts">
// A number of seconds, entered as hours, minutes and seconds (ADR-0011's `duration_hms`), in a
// fieldset its label names: each part a NumberField, which commits as one does, and the total
// is the new value. A total out of `min` and `max` is refused, and it says why, aloud too, as a
// NumberField does; the hint and the error describe the whole. A value of NaN is none yet.
// Ported from microscope's DurationField.vue.
import { computed, ref, useId, watch } from 'vue'
import NumberField from '../ui/NumberField.vue'
import { durationWords, joinDuration, splitDuration, type Duration } from './duration'

const props = withDefaults(
  defineProps<{
    label: string
    min?: number
    max?: number
    readonly?: boolean
    hint?: string
    error?: string
  }>(),
  { min: undefined, max: undefined, readonly: false, hint: undefined, error: undefined },
)
const total = defineModel<number>({ required: true })

const NONE: Duration = { hours: NaN, minutes: NaN, seconds: NaN }
const parts = computed(() => (Number.isNaN(total.value) ? NONE : splitDuration(total.value)))

const PARTS = [
  { part: 'hours', label: 'Hours', unit: 'h', max: undefined, whole: true },
  { part: 'minutes', label: 'Minutes', unit: 'min', max: 59, whole: true },
  { part: 'seconds', label: 'Seconds', unit: 's', max: 59.999999, whole: false },
] as const

const refusal = ref<string>()
watch(total, () => (refusal.value = undefined))

const ids = { hint: useId(), error: useId(), refusal: useId() }
const has = (text: string | undefined) => text !== undefined && text !== ''
const describedBy = computed(
  () =>
    [has(props.hint) ? ids.hint : '', has(props.error) ? ids.error : '', ids.refusal]
      .filter((id) => id !== '')
      .join(' ') || undefined,
)

function set(part: keyof Duration, value: number): void {
  const now = parts.value
  const zero = (n: number) => (Number.isNaN(n) ? 0 : n)
  const next = joinDuration({
    hours: zero(now.hours),
    minutes: zero(now.minutes),
    seconds: zero(now.seconds),
    [part]: zero(value),
  })
  if (props.min !== undefined && next < props.min) {
    refusal.value = `At least ${durationWords(props.min)}`
  } else if (props.max !== undefined && next > props.max) {
    refusal.value = `At most ${durationWords(props.max)}`
  } else {
    refusal.value = undefined
    total.value = next
  }
}
</script>

<template>
  <fieldset class="duration" :aria-describedby="describedBy">
    <legend class="label">{{ label }}</legend>
    <div>
      <div class="parts">
        <NumberField
          v-for="one in PARTS"
          :key="one.part"
          class="part"
          :label="one.label"
          :unit="one.unit"
          :min="0"
          :max="one.max"
          :whole="one.whole"
          :invalid="refusal !== undefined || has(error)"
          :readonly="readonly"
          :model-value="parts[one.part]"
          @update:model-value="set(one.part, $event)"
        />
      </div>
      <p :id="ids.refusal" class="error total" aria-live="polite">{{ refusal }}</p>
    </div>
    <p v-if="has(hint)" :id="ids.hint" class="hint">{{ hint }}</p>
    <p v-if="has(error)" :id="ids.error" class="error">{{ error }}</p>
  </fieldset>
</template>

<style scoped>
.duration {
  display: grid;
  align-content: start;
  gap: var(--space-1);
  min-width: 0;
  margin: 0;
  padding: 0;
  border: 0;
}

.label {
  padding: 0;
  font-weight: var(--weight-semibold);
}

.parts {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-2);
}

.part {
  flex: 1 1 6rem;
}

.hint {
  color: var(--text-muted);
  font-size: var(--font-size-small);
}

.error {
  color: var(--danger);
  font-size: var(--font-size-small);
}

/* Always there, as a live region is heard only once it exists; empty, it takes no room. */
.total:not(:empty) {
  margin-top: var(--space-1);
}
</style>
