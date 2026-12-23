<script setup lang="ts">
// A button that is only one of the Gallery's own icons, as P0.03's IconButton is for the
// registry's (ADR-0007), and P1.20's ImageButton for the live image's: its label is its name,
// shown by a tooltip, which doesn't describe it too, or a screen reader would say it twice. One
// control square, bare unless asked otherwise. What a page puts on it goes to the button.
import type { ButtonKind } from '../../ui/Button.vue'
import type { Drawing } from '../../ui/icons'
import Tooltip from '../../ui/Tooltip.vue'
import DrawnIcon from './DrawnIcon.vue'

withDefaults(
  defineProps<{ drawing: Drawing; label: string; kind?: ButtonKind; disabled?: boolean }>(),
  { kind: 'bare', disabled: false },
)
const emit = defineEmits<{ click: [event: MouseEvent] }>()
defineOptions({ inheritAttrs: false })
</script>

<template>
  <Tooltip :text="label">
    <button
      v-bind="$attrs"
      class="button alone"
      :class="kind"
      type="button"
      :aria-label="label"
      :aria-describedby="undefined"
      :disabled="disabled"
      @click="emit('click', $event)"
    >
      <DrawnIcon :drawing="drawing" />
    </button>
  </Tooltip>
</template>

<style scoped src="../../ui/button.css"></style>
