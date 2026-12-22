<script setup lang="ts">
// The D-pad (ADR-0007), ported from microscope's: x and y as four arrows, and z, the focus,
// below. A button pressed says `press`, and `release` when let go, wherever the pointer has gone,
// as the button keeps it: a page steps on a press and keeps moving while one is held. From the
// keyboard, Enter or Space is a press and its release at once. Each press is released once.
import IconButton from './IconButton.vue'

defineProps<{ label?: string; disabled?: boolean }>()
const emit = defineEmits<{ press: [direction: Direction]; release: [direction: Direction] }>()

/** Where a button moves: along x and y, or z. */
export type Direction = 'up' | 'down' | 'left' | 'right' | 'z-up' | 'z-down'

const BUTTONS: readonly { direction: Direction; label: string }[] = [
  { direction: 'up', label: 'Move up' },
  { direction: 'left', label: 'Move left' },
  { direction: 'right', label: 'Move right' },
  { direction: 'down', label: 'Move down' },
  { direction: 'z-down', label: 'Focus down' },
  { direction: 'z-up', label: 'Focus up' },
]

const held = new Set<Direction>()

function down(event: PointerEvent, direction: Direction) {
  if (event.button !== 0) return
  ;(event.currentTarget as Element).setPointerCapture?.(event.pointerId)
  held.add(direction)
  emit('press', direction)
}

function up(direction: Direction) {
  if (held.delete(direction)) emit('release', direction)
}

/** A click with no pointer's count is the keyboard's. */
function click(event: MouseEvent, direction: Direction) {
  if (event.detail !== 0) return
  emit('press', direction)
  emit('release', direction)
}
</script>

<template>
  <div class="pad" role="group" :aria-label="label ?? 'Move the stage'">
    <IconButton
      v-for="button in BUTTONS"
      :key="button.direction"
      :class="`at-${button.direction}`"
      :icon="button.direction"
      :label="button.label"
      :disabled="disabled"
      kind="primary"
      @pointerdown="down($event, button.direction)"
      @pointerup="up(button.direction)"
      @pointercancel="up(button.direction)"
      @lostpointercapture="up(button.direction)"
      @click="click($event, button.direction)"
    />
  </div>
</template>

<style scoped>
/* The classes are on each IconButton's own button, which scoped styles reach only deeply. */
.pad {
  display: grid;
  grid-template-areas:
    '. up .'
    'left . right'
    '. down .'
    'z-down . z-up';
  grid-template-columns: repeat(3, var(--control));
  gap: var(--space-1);
  justify-content: start;
}

.pad :deep(.at-up) {
  grid-area: up;
}

.pad :deep(.at-left) {
  grid-area: left;
}

.pad :deep(.at-right) {
  grid-area: right;
}

.pad :deep(.at-down) {
  grid-area: down;
}

.pad :deep(.at-z-down) {
  grid-area: z-down;
  margin-block-start: var(--space-2);
}

.pad :deep(.at-z-up) {
  grid-area: z-up;
  margin-block-start: var(--space-2);
}
</style>
