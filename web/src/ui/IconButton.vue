<script setup lang="ts">
// A button that is only an icon (ADR-0007): its label is its name, as `aria-label`, and is
// required, as nothing else names it; a tooltip shows it, and doesn't describe it too, or a
// screen reader would say it twice. One control square; bare unless asked otherwise. What a page
// puts on it goes to the button, as the tooltip around it draws nothing.
import Icon from './Icon.vue'
import Tooltip from './Tooltip.vue'
import type { ButtonKind } from './Button.vue'
import type { IconName } from './icons'

withDefaults(
  defineProps<{
    icon: IconName
    label: string
    id?: string
    disabled?: boolean
    kind?: ButtonKind
  }>(),
  { id: undefined, disabled: false, kind: 'bare' },
)
const emit = defineEmits<{ click: [event: MouseEvent] }>()
defineOptions({ inheritAttrs: false })
</script>

<template>
  <Tooltip :text="label">
    <button
      v-bind="$attrs"
      :id="id"
      class="button alone"
      :class="kind"
      type="button"
      :aria-label="label"
      :aria-describedby="undefined"
      :disabled="disabled"
      @click="emit('click', $event)"
    >
      <Icon :name="icon" />
    </button>
  </Tooltip>
</template>

<style scoped src="./button.css"></style>
