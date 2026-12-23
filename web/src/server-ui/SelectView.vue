<script setup lang="ts">
// A `select` (ADR-0011), on P0.03's Select, with its help and the service's reason when it
// refuses: chosen, it is written at once. Its options' values are any JSON, matched to the
// property's as the conditions match them; a value none of them has is shown as it is. After
// microscope's PropertyControl.vue, its list.
import { computed } from 'vue'
import Field from '../ui/Field.vue'
import Select from '../ui/Select.vue'
import BrokenView from './BrokenView.vue'
import { useBound } from './bound'
import { same } from './condition'
import { formatValue } from './format'
import type { SelectElement } from './types'

const props = defineProps<{ element: SelectElement; own: string }>()
const { value, known, broken, problem, writable, set } = useBound(props.element, props.own, {
  readBackMs: props.element.read_back_ms,
  broken: props.element.broken,
})

/** The options by their place in the list, as P0.03's Select takes a string. */
const options = computed(() =>
  props.element.options.map((option, n) => ({ value: String(n), label: option.label })),
)
const chosen = computed(() =>
  known.value ? props.element.options.findIndex((option) => same(option.value, value.value)) : -1,
)
const unlisted = computed(() =>
  known.value && chosen.value < 0 ? formatValue(value.value) : undefined,
)

function choose(n: string): void {
  const option = props.element.options[Number(n)]
  if (option !== undefined) set(option.value)
}
</script>

<template>
  <BrokenView v-if="broken !== undefined" :label="element.label" :why="broken" />
  <Field v-else :label="element.label" :hint="element.help ?? undefined" :error="problem">
    <Select
      :options="options"
      :model-value="chosen < 0 ? '' : String(chosen)"
      :placeholder="unlisted"
      :readonly="!writable"
      @update:model-value="choose"
    />
  </Field>
</template>
