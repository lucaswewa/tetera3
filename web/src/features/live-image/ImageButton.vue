<script setup lang="ts">
// A button over the live image that is only an icon, as P0.03's IconButton is (ADR-0007), for
// this feature's own icons, which aren't in its registry: its label is its name, shown by a
// tooltip, which doesn't describe it too, or a screen reader would say it twice. Bare, one
// control square, in the buttons' own look. What a page puts on it goes to the button.
import type { Drawing } from '../../ui/icons'
import Tooltip from '../../ui/Tooltip.vue'

defineProps<{ drawing: Drawing; label: string }>()
const emit = defineEmits<{ click: [event: MouseEvent] }>()
defineOptions({ inheritAttrs: false })
</script>

<template>
  <Tooltip :text="label">
    <button
      v-bind="$attrs"
      class="button alone bare"
      type="button"
      :aria-label="label"
      :aria-describedby="undefined"
      @click="emit('click', $event)"
    >
      <svg
        class="icon"
        :viewBox="drawing.viewBox"
        fill="currentColor"
        focusable="false"
        aria-hidden="true"
      >
        <path v-for="(d, i) in drawing.paths" :key="i" :d="d" />
      </svg>
    </button>
  </Tooltip>
</template>

<style scoped src="../../ui/button.css"></style>
<style scoped>
.icon {
  flex: none;
  width: var(--icon);
  height: var(--icon);
}
</style>
