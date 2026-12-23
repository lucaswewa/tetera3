<script setup lang="ts">
// A `toggle` (ADR-0011), on P0.03's Switch, with its help and the service's reason when it
// refuses: turned, it is written at once. Until its value is read, it is reached and not
// turned, as off would say what isn't known. After microscope's PropertyControl.vue, its switch.
import Field from '../ui/Field.vue'
import Switch from '../ui/Switch.vue'
import BrokenView from './BrokenView.vue'
import { useBound } from './bound'
import type { ToggleElement } from './types'

const props = defineProps<{ element: ToggleElement; own: string }>()
const { value, known, broken, problem, writable, set } = useBound(props.element, props.own, {
  readBackMs: props.element.read_back_ms,
  broken: props.element.broken,
})
</script>

<template>
  <BrokenView v-if="broken !== undefined" :label="element.label" :why="broken" />
  <Field v-else :label="element.label" :hint="element.help ?? undefined" :error="problem">
    <Switch
      :model-value="value === true"
      :readonly="!writable || !known"
      @update:model-value="set"
    />
  </Field>
</template>
