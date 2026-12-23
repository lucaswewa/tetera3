<script setup lang="ts">
// The live image (P1.20), ported from microscope's `web/src/live/LiveImage.vue`, for every tab
// that shows what the camera sees: its preview drawn to a canvas, from the `preview` Thing's
// WebSocket when its description has one (ADR-0023), else from its MJPEG stream, through P1.10's
// `watchFrames`. The image lies in its box fitted, letterboxed, or filling it, cropped; its frame
// rate is shown in a corner. It watches only while it is on screen, the page is shown, the service
// connected and the stream not turned off (the preferences), and says why when there is no image.
// It flashes at the capture's event, and when `flashLiveImages` is called. It says where its image
// is double-clicked. Each frame drawn is counted on the canvas, as `data-frames`.
import {
  computed,
  onBeforeUnmount,
  onMounted,
  ref,
  shallowRef,
  useTemplateRef,
  watch,
  watchEffect,
} from 'vue'
import { useConnectionStore, useThingsStore, watchFrames, type FrameState } from '../../api'
import Button from '../../ui/Button.vue'
import { pointOn, viewportFor, type Fit, type Point, type Size } from './fit'
import { CAPTURE_EVENT, FLASH_MS, useFlashes, type ThingEventName } from './flash'
import { useLiveImagePreferences } from './preferences'
import { FrameRate, RATE_WINDOW, formatRate } from './rate'
import { PreviewSocket } from './socket'
import { MJPEG_STREAM, PREVIEW, streamAt, type LiveSource } from './source'

const props = withDefaults(
  defineProps<{
    /** The Thing whose streams it shows. */
    thing?: string
    /** Its MJPEG stream: `mjpeg_stream`, or the smaller `lores_mjpeg_stream`. */
    stream?: string
    /** Its WebSocket if it has one, else its MJPEG stream; or one alone. */
    source?: LiveSource
    /** Its WebSocket's name: its first if none. */
    socket?: string
    /** Fitted in its box, letterboxed; or filling it, cropped. */
    fit?: Fit
    /** Whether its frame rate is shown. */
    showRate?: boolean
    /** Its name, as a screen reader says it. */
    label?: string
    /** The event it flashes at: the capture's, unless told; none if null. */
    flashOn?: ThingEventName | null
  }>(),
  {
    thing: PREVIEW,
    stream: MJPEG_STREAM,
    source: 'auto',
    socket: undefined,
    fit: 'fit',
    showRate: true,
    label: 'The live image',
    flashOn: () => CAPTURE_EVENT,
  },
)

const emit = defineEmits<{
  /** A double-click on the image: where, from its centre, as shares of its width and height. */
  doubleClick: [point: Point]
}>()

/** What it shows: the image, or why there is none. */
type Status = 'off' | 'offline' | 'connecting' | 'none' | 'error' | 'live'

const connection = useConnectionStore()
const things = useThingsStore()
const preferences = useLiveImagePreferences()
const root = useTemplateRef<HTMLElement>('root')
const canvas = useTemplateRef<HTMLCanvasElement>('canvas')

const mounted = ref(false)
const onScreen = ref(true)
const pageShown = ref(document.visibilityState !== 'hidden')
const frameState = ref<FrameState>('connecting')
const why = ref<string>()
const framed = ref(false)
const rate = ref(0)
/** Its box, CSS pixels. */
const box = shallowRef<Size>({ width: 0, height: 0 })
/** The frames' size, as the last one drawn had it. */
const image = shallowRef<Size>()

const at = computed(() =>
  streamAt(connection.client, props.thing, connection.descriptions?.[props.thing], {
    source: props.source,
    stream: props.stream,
    socket: props.socket,
  }),
)
/** The stream, by its kind and URL: a new description of the same stream isn't a new one. */
const streamKey = computed(() =>
  at.value === undefined ? undefined : `${at.value.kind} ${at.value.url.href}`,
)

/** Whether a stream is wanted now. */
const watching = computed(
  () =>
    mounted.value &&
    !preferences.streamOff &&
    onScreen.value &&
    pageShown.value &&
    connection.state === 'connected',
)

/** The viewport the WebSocket asks for: its box, at the screen's pixels. */
const viewport = computed(() =>
  viewportFor(box.value, window.devicePixelRatio || 1, props.fit, image.value),
)

const meter = new FrameRate()
let quiet: ReturnType<typeof setTimeout> | undefined
let drawn = 0

function draw(frame: ImageBitmap): void {
  const target = canvas.value
  if (target === null) return
  if (image.value?.width !== frame.width || image.value.height !== frame.height) {
    image.value = { width: frame.width, height: frame.height }
  }
  if (target.width !== frame.width) target.width = frame.width
  if (target.height !== frame.height) target.height = frame.height
  target.getContext('2d')?.drawImage(frame, 0, 0)
  drawn += 1
  target.dataset.frames = String(drawn)
  framed.value = true
  rate.value = meter.drawn(performance.now())
  // Once frames stop, the rate falls as they leave its window.
  clearTimeout(quiet)
  quiet = setTimeout(() => (rate.value = meter.at(performance.now())), RATE_WINDOW)
}

function told(state: FrameState, said?: string): void {
  frameState.value = state
  why.value = said
}

watch(
  [streamKey, watching],
  (_, __, onCleanup) => {
    const found = at.value
    if (found === undefined || !watching.value) return
    framed.value = false
    told('connecting')
    meter.reset()
    rate.value = 0
    if (found.kind === 'mjpeg') {
      const leave = watchFrames(connection.client, found.url, {
        onFrame: draw,
        onState: (state, error) => told(state, error?.message),
      })
      onCleanup(leave)
      return
    }
    const socket = new PreviewSocket(
      connection.client,
      found.url,
      { onFrame: (frame) => draw(frame), onState: told },
      viewport.value,
    )
    const stopAsking = watch(viewport, (asked) => socket.ask(asked))
    onCleanup(() => {
      stopAsking()
      socket.close()
    })
  },
  { immediate: true },
)

const status = computed<Status>(() => {
  if (preferences.streamOff) return 'off'
  if (connection.state === 'reconnecting' || connection.state === 'lost') return 'offline'
  if (connection.descriptions === undefined) return 'connecting'
  if (at.value === undefined) return 'none'
  if (frameState.value === 'error') return 'error'
  return framed.value ? 'live' : 'connecting'
})

const said = computed(() => {
  switch (status.value) {
    case 'off':
      return 'The live image is turned off.'
    case 'offline':
      return 'No connection to the microscope.'
    case 'none':
      return 'This microscope has no live image.'
    case 'error':
      return `The live image isn’t available: ${(why.value ?? 'its stream failed').replace(/\.$/, '')}.`
    default:
      return 'Connecting to the camera…'
  }
})

// Each flash is a new element, which starts its fade again; it goes once the flash is over.
const flashing = ref(0)
let flashes = 0
let flashTimer: ReturnType<typeof setTimeout> | undefined
function flash(): void {
  flashes += 1
  flashing.value = flashes
  clearTimeout(flashTimer)
  flashTimer = setTimeout(() => (flashing.value = 0), FLASH_MS)
}
watch(useFlashes(), flash)
// The capture's event, while the stream is watched: the Thing's own stream of events tells it.
watchEffect((onCleanup) => {
  const event = props.flashOn
  if (event === null || !watching.value) return
  const live = things.thing(event.thing)
  if (live !== undefined) onCleanup(live.onEvent(event.event, flash))
})

function picked(event: MouseEvent): void {
  const target = canvas.value
  if (target === null || !framed.value || image.value === undefined) return
  const rect = target.getBoundingClientRect()
  const spot = { x: event.clientX - rect.left, y: event.clientY - rect.top }
  const point = pointOn(spot, rect, image.value, props.fit)
  if (point !== undefined) emit('doubleClick', point)
}

function shown(): void {
  pageShown.value = document.visibilityState !== 'hidden'
}

let onScreenObserver: IntersectionObserver | undefined
let sizeObserver: ResizeObserver | undefined
onMounted(() => {
  document.addEventListener('visibilitychange', shown)
  const element = root.value
  if (element !== null) {
    const rect = element.getBoundingClientRect()
    box.value = { width: rect.width, height: rect.height }
    if (typeof IntersectionObserver !== 'undefined') {
      onScreenObserver = new IntersectionObserver((entries) => {
        onScreen.value = entries[entries.length - 1]?.isIntersecting ?? onScreen.value
      })
      onScreenObserver.observe(element)
    }
    if (typeof ResizeObserver !== 'undefined') {
      sizeObserver = new ResizeObserver((entries) => {
        const size = entries[entries.length - 1]?.contentRect
        if (size !== undefined) box.value = { width: size.width, height: size.height }
      })
      sizeObserver.observe(element)
    }
  }
  mounted.value = true
})
onBeforeUnmount(() => {
  document.removeEventListener('visibilitychange', shown)
  onScreenObserver?.disconnect()
  sizeObserver?.disconnect()
  clearTimeout(quiet)
  clearTimeout(flashTimer)
})
</script>

<template>
  <div ref="root" class="live-image" :class="fit" :data-status="status" :data-source="at?.kind">
    <canvas
      v-show="status !== 'off'"
      ref="canvas"
      class="image"
      role="img"
      :aria-label="label"
      @dblclick="picked"
    />
    <p v-if="showRate && status === 'live'" class="rate">
      <span class="visually-hidden">Frame rate: </span>{{ formatRate(rate) }}
    </p>
    <div v-if="status !== 'live'" class="cover">
      <div class="said">
        <p role="status">{{ said }}</p>
        <Button v-if="status === 'off'" label="Turn it on" @click="preferences.streamOff = false" />
      </div>
    </div>
    <div v-if="flashing" :key="flashing" class="flash" data-flash aria-hidden="true" />
  </div>
</template>

<style scoped>
.live-image {
  position: relative;
  display: block;
  inline-size: 100%;
  block-size: 100%;
  min-inline-size: 0;
  min-block-size: 0;
  overflow: hidden;
  background: var(--surface-open);
}

.image {
  display: block;
  inline-size: 100%;
  block-size: 100%;
  object-fit: contain;
}

.fill .image {
  object-fit: cover;
}

/* The frame rate, in a corner, on what is raised over the image. */
.rate {
  position: absolute;
  inset-block-end: var(--space-2);
  inset-inline-start: var(--space-2);
  padding: 0 var(--space-2);
  border-radius: var(--radius-control);
  background: var(--surface-raised);
  box-shadow: var(--shadow-card);
  color: var(--text);
  font-size: var(--font-size-small);
  font-variant-numeric: tabular-nums;
  pointer-events: none;
}

.cover {
  position: absolute;
  inset: 0;
  display: flex;
  align-items: center;
  justify-content: center;
  padding: var(--space-6);
}

.said {
  display: grid;
  gap: var(--space-3);
  justify-items: center;
  max-inline-size: 28rem;
  padding: var(--space-4) var(--space-6);
  border-radius: var(--radius-raised);
  background: var(--surface-raised);
  box-shadow: var(--shadow-float);
  color: var(--text);
  text-align: center;
}

/* A capture's flash: light over the image, fading. Where the reader asks for less motion, it
   doesn't fade: it is held, fainter, until it goes. */
.flash {
  position: absolute;
  inset: 0;
  background: var(--overlay-line);
  opacity: 0;
  pointer-events: none;
  animation: live-image-flash var(--motion-long) var(--motion-curve);
}

@keyframes live-image-flash {
  from {
    opacity: 0.7;
  }

  to {
    opacity: 0;
  }
}

@media (prefers-reduced-motion: reduce) {
  .flash {
    opacity: 0.3;
  }
}
</style>
