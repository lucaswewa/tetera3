<script setup lang="ts">
// A `number` or an `integer` (ADR-0011), on P0.03's NumberField, with its unit, limits, step and
// help, and the service's reason when it refuses a value; a number entered as `duration_hms`,
// as hours, minutes and seconds. The arrows step it, and steps are written once they stop
// (`DEBOUNCE`); Enter, or leaving it, writes what was typed at once. Read-only when the
// description has no form to write it. After microscope's PropertyControl.vue, its number field.
import { computed } from 'vue'
import Field from '../ui/Field.vue'
import NumberField from '../ui/NumberField.vue'
import BrokenView from './BrokenView.vue'
import DurationField from './DurationField.vue'
import { useBound } from './bound'
import type { IntegerElement, NumberElement } from './types'

const props = defineProps<{ element: NumberElement | IntegerElement; own: string }>()
const { value, broken, problem, writable, change, flush } = useBound(props.element, props.own, {
  readBackMs: props.element.read_back_ms,
  broken: props.element.broken,
})
const number = computed(() => (typeof value.value === 'number' ? value.value : NaN))
const duration = props.element.kind === 'number' && props.element.input === 'duration_hms'
const given = <T,>(field: T | null | undefined): T | undefined => field ?? undefined

/** What was committed, written: once the field has had the key or the focus, which it commits on. */
function commit(): void {
  queueMicrotask(flush)
}
</script>

<template>
  <BrokenView v-if="broken !== undefined" :label="element.label" :why="broken" />
  <div v-else-if="duration" class="commits" @keydown.enter="commit" @focusout="commit">
    <DurationField
      :label="element.label"
      :min="given(element.min)"
      :max="given(element.max)"
      :readonly="!writable"
      :hint="given(element.help)"
      :error="problem"
      :model-value="number"
      @update:model-value="change"
    />
  </div>
  <Field v-else :label="element.label" :hint="given(element.help)" :error="problem">
    <div class="commits" @keydown.enter="commit" @focusout="commit">
      <NumberField
        :model-value="number"
        :min="given(element.min)"
        :max="given(element.max)"
        :step="given(element.step)"
        :whole="element.kind === 'integer'"
        :unit="given(element.unit)"
        :readonly="!writable"
        @update:model-value="change"
      />
    </div>
  </Field>
</template>

<style scoped>
.commits {
  min-width: 0;
}
</style>
