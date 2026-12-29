<script setup lang="ts">
// A number of the camera's panel on the Control tab (P3.10), drawn as P1.12's NumberView draws one
// but shown to the camera's step, as M2's Checkpoint B asked: the Alvium holds an exposure of
// 10 ms as 10.000036999999999 ms, on its steps of 0.013495 ms, and the field shows 10.000037.
// What is typed is written as typed, and the camera keeps it to its steps. One whose Thing lacks
// its property is drawn by the panel's own renderer, which says so; so is a duration
// (`CameraControls.vue`).
import { computed } from 'vue'
import {
  PanelView,
  useBound,
  useShows,
  type IntegerElement,
  type NumberElement,
} from '../../server-ui'
import Field from '../../ui/Field.vue'
import NumberField from '../../ui/NumberField.vue'
import { toStep } from './camera'

const props = defineProps<{ element: NumberElement | IntegerElement; own: string }>()
const { value, broken, problem, writable, change, flush } = useBound(props.element, props.own, {
  readBackMs: props.element.read_back_ms,
  broken: props.element.broken,
})
const shows = useShows(props.element.when, props.own)
const number = computed(() =>
  typeof value.value === 'number' ? toStep(value.value, props.element.step) : NaN,
)
const given = <T,>(field: T | null | undefined): T | undefined => field ?? undefined

/** What was committed, written: once the field has had the key or the focus, which it commits on. */
function commit(): void {
  queueMicrotask(flush)
}
</script>

<template>
  <PanelView v-if="broken !== undefined" :panel="{ elements: [element] }" :own="own" />
  <div v-else-if="shows" class="element" :data-kind="element.kind">
    <Field :label="element.label" :hint="given(element.help)" :error="problem">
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
  </div>
</template>

<style scoped>
.element,
.commits {
  min-width: 0;
}
</style>
