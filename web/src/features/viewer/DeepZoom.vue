<script setup lang="ts">
// A deep-zoom picture (P4.09), after Tetera's `DeepZoom.vue` and microscope's: OpenSeadragon in its
// box, through the wrapper (deepZoom.ts), its descriptor and tiles fetched by the app's client. The
// wheel, a drag and a double-click are the library's, and its navigator. The Gallery's viewer
// calls what it exposes, as it calls P1.27's ZoomPan, so its buttons and keys are the same for
// every picture: fit, zoom in and out, and pan. Its looks, a CSS filter, are drawn on the picture
// and not on the navigator. It says whether it is busy, whether its view is sharp, and its scale.
import { onBeforeUnmount, onMounted, ref, shallowRef, useTemplateRef, watch } from 'vue'
import { useClient } from '../../api'
import { MOST_PIXELS, ZOOM_STEP } from '../gallery/zoom'
import { openDeepZoom, type DeepZoomView, type Size } from './deepZoom'

const props = withDefaults(
  defineProps<{
    /** The descriptor's URL: its tiles are beside it. */
    src: string
    /** What it is, for a screen reader. */
    label: string
    /** Its looks, as a CSS filter. */
    filter?: string
  }>(),
  { filter: 'none' },
)
const emit = defineEmits<{
  /** The picture is shown, at its size; or it can't be. */
  shown: [size: Size | undefined]
  /** What couldn't be had, said whole: the picture, or a tile of it once it is shown. */
  failed: [said: string]
}>()

const client = useClient()
const element = useTemplateRef<HTMLElement>('element')
/** How many CSS pixels one of the picture's pixels spans, as P1.27's ZoomPan says it. */
const view = shallowRef({ scale: 1 })
const busy = ref(true)
const sharp = ref(false)
let zoom: DeepZoomView | undefined

function open(): void {
  zoom?.close()
  zoom = undefined
  const box = element.value
  if (box === null) return
  busy.value = true
  sharp.value = false
  let shown = false
  const still = window.matchMedia?.('(prefers-reduced-motion: reduce)').matches ?? false
  zoom = openDeepZoom(
    box,
    client,
    new URL(props.src),
    {
      view: (scale) => (view.value = { scale }),
      shown: (size) => {
        shown = size !== undefined
        busy.value = false
        emit('shown', size)
      },
      failed: (why) =>
        emit(
          'failed',
          shown
            ? `A part of the picture can’t be shown: ${why}`
            : `The picture can’t be shown: ${why}`,
        ),
      sharp: (now) => (sharp.value = now),
    },
    { still, step: ZOOM_STEP, mostPixels: MOST_PIXELS },
  )
}

onMounted(open)
watch(() => props.src, open)
onBeforeUnmount(() => {
  zoom?.close()
  zoom = undefined
})

defineExpose({
  fit: () => zoom?.home(),
  zoomIn: () => zoom?.zoomBy(ZOOM_STEP),
  zoomOut: () => zoom?.zoomBy(1 / ZOOM_STEP),
  /** Moves the picture by `dx` and `dy` CSS pixels, as far as its edges let it. */
  pan: (dx: number, dy: number) => zoom?.panBy(dx, dy),
  view,
})
</script>

<template>
  <div
    class="deep"
    role="img"
    :aria-label="label"
    :aria-busy="busy ? 'true' : 'false'"
    :data-sharp="sharp ? 'true' : 'false'"
    :data-scale="view.scale"
  >
    <div ref="element" class="pictures" :style="{ '--looks': filter }" />
  </div>
</template>

<style scoped>
.deep {
  position: relative;
  overflow: clip;
  background: var(--surface-rail);
}

.pictures {
  position: absolute;
  inset: 0;
}

/* The picture, in its looks; the navigator shows it as it is. */
.pictures :deep(.openseadragon-canvas) {
  filter: var(--looks);
}

/* The library draws its navigator in its own colours: here, the theme's. */
.pictures :deep(.navigator) {
  border: var(--hairline) solid var(--line-field) !important;
  border-radius: var(--radius-raised);
  background: var(--surface-raised) !important;
  box-shadow: var(--shadow-float);
}

.pictures :deep(.navigator .displayregion) {
  border-color: var(--accent-fill) !important;
}
</style>
