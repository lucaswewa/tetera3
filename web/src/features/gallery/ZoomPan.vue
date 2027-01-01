<script setup lang="ts">
// A picture to zoom and pan (P1.27), in place of microscope's OpenSeadragon, which draws a
// deep-zoom picture alone (P4.09): what the slot draws, `picture` CSS pixels at a scale of 1, is
// drawn at the view's scale and place in the box (zoom.ts). The wheel zooms about the pointer, a
// drag pans, a double-click zooms in there, or out with Shift. The viewer's buttons and keys call
// what it exposes. Zoomed in to twice the picture's pixels or more, each is drawn as a square.
import { computed, onBeforeUnmount, onMounted, ref, useTemplateRef, watch } from 'vue'
import {
  fitted,
  kept,
  pannedBy,
  resized,
  showsAll,
  zoomed,
  zoomedAt,
  ZOOM_STEP,
  type Point,
  type Size,
  type View,
} from './zoom'

const props = defineProps<{
  /** What the slot draws, at a scale of 1; none until it is known. */
  picture: Size | undefined
}>()

const NONE: Size = { width: 0, height: 0 }
const surface = useTemplateRef<HTMLElement>('surface')
const box = ref<Size>(NONE)
const view = ref<View>({ scale: 1, x: 0, y: 0 })
const drawn = computed(() => props.picture ?? NONE)

/** All of the picture, as large as fits. */
function fit(): void {
  view.value = fitted(box.value, drawn.value)
}

function zoomIn(): void {
  view.value = zoomed(view.value, box.value, drawn.value, ZOOM_STEP)
}

function zoomOut(): void {
  view.value = zoomed(view.value, box.value, drawn.value, 1 / ZOOM_STEP)
}

/** Moves the picture by `dx` and `dy` CSS pixels, as far as its edges let it. */
function pan(dx: number, dy: number): void {
  view.value = pannedBy(view.value, box.value, drawn.value, dx, dy)
}

const all = computed(() => showsAll(view.value, box.value, drawn.value))

watch(
  () => props.picture,
  (now, before) => {
    // Another frame of the same size keeps the view; another size shows all of it.
    if (now === undefined) return
    if (before === undefined || now.width !== before.width || now.height !== before.height) fit()
    else view.value = kept(view.value, box.value, now)
  },
)

function sized(next: Size): void {
  const before = box.value
  box.value = next
  view.value = resized(view.value, before, next, drawn.value)
}

let observer: ResizeObserver | undefined
onMounted(() => {
  const element = surface.value
  if (element === null) return
  const { width, height } = element.getBoundingClientRect()
  sized({ width, height })
  if (typeof ResizeObserver === 'undefined') return
  observer = new ResizeObserver((entries) => {
    const rect = entries[0]?.contentRect
    if (rect !== undefined) sized({ width: rect.width, height: rect.height })
  })
  observer.observe(element)
})
onBeforeUnmount(() => observer?.disconnect())

/** Where `event` is in the box. */
function pointOf(event: MouseEvent): Point {
  const rect = surface.value?.getBoundingClientRect()
  return { x: event.clientX - (rect?.left ?? 0), y: event.clientY - (rect?.top ?? 0) }
}

/** The wheel's turn as the zoom's steps: a notch is one, a touchpad's slide less. */
function steps(event: WheelEvent): number {
  const lines = event.deltaMode === 1 ? 33 : event.deltaMode === 2 ? box.value.height : 1
  return Math.max(-1, Math.min(1, (-event.deltaY * lines) / 100))
}

function wheel(event: WheelEvent): void {
  const turned = steps(event)
  if (turned === 0) return
  view.value = zoomedAt(view.value, box.value, drawn.value, pointOf(event), ZOOM_STEP ** turned)
}

function doubleClick(event: MouseEvent): void {
  const factor = event.shiftKey ? 1 / ZOOM_STEP : ZOOM_STEP
  view.value = zoomedAt(view.value, box.value, drawn.value, pointOf(event), factor)
}

/** The pointer that drags, and where it was. */
const dragging = ref<{ id: number; at: Point }>()

function down(event: PointerEvent): void {
  if (event.button !== 0 || dragging.value !== undefined) return
  dragging.value = { id: event.pointerId, at: { x: event.clientX, y: event.clientY } }
  surface.value?.setPointerCapture?.(event.pointerId)
}

function move(event: PointerEvent): void {
  const drag = dragging.value
  if (drag === undefined || drag.id !== event.pointerId) return
  pan(event.clientX - drag.at.x, event.clientY - drag.at.y)
  dragging.value = { id: drag.id, at: { x: event.clientX, y: event.clientY } }
}

function up(event: PointerEvent): void {
  if (dragging.value?.id !== event.pointerId) return
  dragging.value = undefined
  if (surface.value?.hasPointerCapture?.(event.pointerId) === true) {
    surface.value.releasePointerCapture(event.pointerId)
  }
}

const layer = computed(() => ({
  inlineSize: `${drawn.value.width}px`,
  blockSize: `${drawn.value.height}px`,
  transform: `translate(${view.value.x}px, ${view.value.y}px) scale(${view.value.scale})`,
}))

defineExpose({ fit, zoomIn, zoomOut, pan, view, showsAll: all })
</script>

<template>
  <div
    ref="surface"
    class="surface"
    :class="{ dragging: dragging !== undefined, movable: !all }"
    @wheel.prevent="wheel"
    @dblclick="doubleClick"
    @pointerdown="down"
    @pointermove="move"
    @pointerup="up"
    @pointercancel="up"
  >
    <div
      v-show="picture !== undefined"
      class="layer"
      :class="{ squares: view.scale >= 2 }"
      :style="layer"
    >
      <slot />
    </div>
  </div>
</template>

<style scoped>
.surface {
  position: relative;
  overflow: hidden;
  cursor: zoom-in;
  touch-action: none;
  user-select: none;
}

.surface.movable {
  cursor: grab;
}

.surface.dragging {
  cursor: grabbing;
}

.layer {
  position: absolute;
  inset-block-start: 0;
  inset-inline-start: 0;
  transform-origin: 0 0;
}

.layer.squares {
  image-rendering: pixelated;
}

:slotted(img),
:slotted(canvas) {
  display: block;
  inline-size: 100%;
  block-size: 100%;
}
</style>
