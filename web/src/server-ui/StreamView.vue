<script setup lang="ts">
// A camera's small live stream (ADR-0011's `stream`), through P1.10's MJPEG reader: each frame
// drawn to a canvas, an image that its label names. It watches the shared stream only while it
// is on screen, the page is shown and the service connected; until a frame comes, or when none
// can, it says why over the image. Each frame drawn is counted on the canvas, as `data-frames`.
// Ported from microscope's LiveImage.vue and MiniStream.vue, on P1.10's `watchFrames`.
import { computed, onBeforeUnmount, onMounted, ref, useTemplateRef, watchEffect } from 'vue'
import { consume, useConnectionStore, watchFrames, type ApiError, type FrameState } from '../api'
import { CAMERA, streamOf } from './stream'
import { thingOf } from './types'

const props = withDefaults(defineProps<{ camera?: string | null; label?: string | null }>(), {
  camera: undefined,
  label: undefined,
})
const connection = useConnectionStore()
const root = useTemplateRef<HTMLElement>('root')
const canvas = useTemplateRef<HTMLCanvasElement>('canvas')

const camera = computed(() => thingOf(props.camera, CAMERA))
const named = computed(() => props.label ?? `The live image from ${camera.value}`)
const at = computed(() => streamOf(connection.descriptions, camera.value))
const url = computed(() => {
  const found = at.value
  const td = found === undefined ? undefined : connection.descriptions?.[found.thing]
  if (found === undefined || td === undefined) return undefined
  return consume(connection.client, found.thing, td).streamUrl(found.stream)
})

const onScreen = ref(true)
const pageShown = ref(document.visibilityState !== 'hidden')
const state = ref<FrameState>('connecting')
const error = ref<ApiError>()
const framed = ref(false)
let drawn = 0

function draw(frame: ImageBitmap): void {
  const target = canvas.value
  if (target === null) return
  if (target.width !== frame.width || target.height !== frame.height) {
    target.width = frame.width
    target.height = frame.height
  }
  target.getContext('2d')?.drawImage(frame, 0, 0)
  drawn += 1
  target.dataset.frames = String(drawn)
  framed.value = true
}

watchEffect((onCleanup) => {
  const address = url.value
  if (address === undefined || connection.state !== 'connected') return
  if (!onScreen.value || !pageShown.value) return
  framed.value = false
  const leave = watchFrames(connection.client, address, {
    onFrame: draw,
    onState: (now, why) => {
      state.value = now
      error.value = why
    },
  })
  onCleanup(leave)
})

const status = computed(() => {
  if (connection.state !== 'connected') return 'offline'
  if (url.value === undefined) return connection.descriptions === undefined ? 'connecting' : 'none'
  if (state.value === 'error') return 'error'
  return framed.value ? 'live' : 'connecting'
})

const said = computed(() => {
  if (status.value === 'offline') return 'No connection to the service.'
  if (status.value === 'none') return `The live image isn’t available: ${camera.value} has none.`
  if (status.value === 'error') {
    return `The live image isn’t available: ${error.value?.message ?? 'the stream failed'}.`
  }
  return 'Connecting to the camera…'
})

function shown(): void {
  pageShown.value = document.visibilityState !== 'hidden'
}

let observer: IntersectionObserver | undefined
onMounted(() => {
  document.addEventListener('visibilitychange', shown)
  if (typeof IntersectionObserver === 'undefined' || root.value === null) return
  observer = new IntersectionObserver((entries) => {
    onScreen.value = entries[entries.length - 1]?.isIntersecting ?? onScreen.value
  })
  observer.observe(root.value)
})
onBeforeUnmount(() => {
  document.removeEventListener('visibilitychange', shown)
  observer?.disconnect()
})
</script>

<template>
  <div ref="root" class="stream" :data-status="status">
    <canvas ref="canvas" class="image" role="img" :aria-label="named" />
    <div v-if="status !== 'live'" class="cover">
      <p class="said" role="status">{{ said }}</p>
    </div>
  </div>
</template>

<style scoped>
.stream {
  position: relative;
  width: 100%;
  max-width: 20rem;
  aspect-ratio: 4 / 3;
  overflow: hidden;
  border: var(--hairline) solid var(--line-hairline);
  border-radius: var(--radius-control);
  background: var(--surface-open);
}

.image {
  display: block;
  width: 100%;
  height: 100%;
  object-fit: contain;
}

.cover {
  position: absolute;
  inset: 0;
  display: flex;
  align-items: center;
  justify-content: center;
  padding: var(--space-3);
}

.said {
  max-width: 100%;
  padding: var(--space-2) var(--space-3);
  border-radius: var(--radius-control);
  background: var(--surface-raised);
  box-shadow: var(--shadow-card);
  color: var(--text);
  font-size: var(--font-size-small);
  text-align: center;
}
</style>
