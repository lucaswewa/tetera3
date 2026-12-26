<script setup lang="ts">
// The Gallery's viewer (P1.27), after microscope's `web/src/gallery/ImageViewer.vue`, over the
// tab, which it hides from the keyboard and a screen reader while it is open. It shows what the
// dataset's card type says: a picture, or its frames, one at a time, each its preview or, with
// none, its raw pixels drawn here (raw.ts), to zoom and pan (ZoomPan). A dataset of frames plays
// them (playback.ts). Deep zoom comes in M4.
//
// Its keys: + and − zoom, 0 shows all of it, the arrows pan, comma and full stop go to the
// frame before and the next, and Escape closes it.
//
// On a microscope that asks for its token, a picture is fetched with it (P2.22, ADR-0033), and
// shown from an object URL; one that can't be fetched is said as one that couldn't be loaded.
import { computed, nextTick, onMounted, ref, shallowRef, useId, useTemplateRef, watch } from 'vue'
import { messageOf, useConnectionStore, useImageSource, useThing, type TypedThing } from '../../api'
import Field from '../../ui/Field.vue'
import IconButton from '../../ui/IconButton.vue'
import NumberField from '../../ui/NumberField.vue'
import Slider from '../../ui/Slider.vue'
import Switch from '../../ui/Switch.vue'
import { resolve, type Details, type Entry } from './cards'
import { FrameIndex } from './frames'
import { GALLERY_ICONS } from './icons'
import { usePlayback } from './playback'
import { toRgba, type FrameShape } from './raw'
import ToolButton from './ToolButton.vue'
import ZoomPan from './ZoomPan.vue'
import type { Size } from './zoom'

const props = defineProps<{
  entry: Entry
  /** The client's root, which the entry's links are under. */
  root: URL
}>()
const emit = defineEmits<{ close: [] }>()

/** How far an arrow pans, CSS pixels. */
const PAN = 48

const connection = useConnectionStore()
const gallery = useThing('gallery')
const titleId = useId()
const dialog = useTemplateRef<HTMLElement>('dialog')
const zoom = useTemplateRef<InstanceType<typeof ZoomPan>>('zoom')
const canvas = useTemplateRef<HTMLCanvasElement>('canvas')

const card = computed(() => props.entry.card)
const viewer = computed(() => card.value.viewer.type)

/** What is drawn: a picture from its URL, or a frame's pixels on the canvas. */
type Source = { kind: 'image'; src: string; index: number } | { kind: 'pixels'; index: number }
const source = shallowRef<Source>()
/** The picture's `src`: its URL, or its bytes fetched with the token. */
const imageSource = useImageSource(
  () => (source.value?.kind === 'image' ? source.value.src : undefined),
  { client: connection.client, failed: () => broke() },
)
const picture = ref<Size>()
const waiting = ref(true)
const failure = ref<string>()

const details = shallowRef<Details>()
const index = ref(0)
const count = computed(() => Math.max(props.entry.frames, details.value?.dataset.frames ?? 0))
const frames = computed(() => viewer.value === 'frames')
const { playing, seconds, loop, play, pause, shown } = usePlayback(index, () => count.value)
let frameIndex: FrameIndex | undefined

const said = computed(() =>
  frames.value ? `Frame ${index.value + 1} of ${count.value}` : card.value.name,
)
const alt = computed(() =>
  frames.value ? `${card.value.name}, frame ${index.value + 1} of ${count.value}` : card.value.name,
)
const scale = computed(() => `${Math.round((zoom.value?.view.scale ?? 1) * 100)}%`)

/** Each draw is numbered: only the newest is shown. */
let draws = 0

/** The frame `at` drawn: its preview, or its raw pixels. */
async function draw(at: number): Promise<void> {
  const mine = (draws += 1)
  failure.value = undefined
  waiting.value = true
  try {
    const item = await frameIndex?.item(at)
    if (mine !== draws) return
    if (item === undefined) throw new Error('the dataset has no such frame yet')
    if (item.preview != null) {
      // Its picture's `load` finishes the draw.
      source.value = { kind: 'image', src: resolve(item.preview, props.root), index: at }
      return
    }
    const shape = details.value?.dataset.shape
    if (shape == null) throw new Error('the dataset doesn’t say its frames’ shape')
    const bytes = await connection.client.call(
      new URL(item.raw, props.root),
      { accept: 'application/octet-stream' },
      (response) => response.arrayBuffer(),
    )
    if (mine !== draws) return
    const rgba = toRgba(new Uint8Array(bytes), shape)
    source.value = { kind: 'pixels', index: at }
    await nextTick()
    paint(rgba, shape)
    picture.value = { width: shape.width, height: shape.height }
    finished(at)
  } catch (error) {
    if (mine !== draws) return
    failure.value = `Frame ${at + 1} can’t be shown: ${messageOf(error)}`
    waiting.value = false
  }
}

/** `rgba` drawn on the canvas, at the frame's size. */
function paint(rgba: Uint8ClampedArray, { width, height }: FrameShape): void {
  const element = canvas.value
  const context = element?.getContext('2d')
  if (element == null || context == null) throw new Error('this browser can’t draw it')
  element.width = width
  element.height = height
  const image = context.createImageData(width, height)
  image.data.set(rgba)
  context.putImageData(image, 0, 0)
}

/** What is drawn has been: the next frame follows, if it plays. */
function finished(at: number): void {
  waiting.value = false
  if (frames.value) shown(at)
}

function loaded(event: Event): void {
  const image = event.target as HTMLImageElement
  const drawn = source.value
  if (drawn?.kind !== 'image') return
  picture.value = { width: image.naturalWidth, height: image.naturalHeight }
  finished(drawn.index)
}

function broke(): void {
  const drawn = source.value
  if (drawn === undefined) return
  failure.value = frames.value
    ? `Frame ${drawn.index + 1} can’t be shown: it couldn’t be loaded`
    : 'The picture can’t be shown: it couldn’t be loaded'
  waiting.value = false
}

/** Opens what the viewer shows: at once for a picture, once the gallery is known for frames. */
function open(): void {
  const link = props.entry.links.viewer
  if (viewer.value === 'image') {
    if (link == null) {
      failure.value = 'The picture can’t be shown: the dataset has none'
      waiting.value = false
    } else source.value = { kind: 'image', src: resolve(link, props.root), index: 0 }
    return
  }
  if (viewer.value !== 'frames') {
    waiting.value = false
    return
  }
  const stop = watch(
    [gallery, () => connection.descriptions],
    ([thing, descriptions]) => {
      if (thing === undefined && descriptions === undefined) return
      queueMicrotask(() => stop())
      if (thing !== undefined) void openFrames(thing)
      else {
        failure.value = 'The frames can’t be shown: the service has no gallery'
        waiting.value = false
      }
    },
    { immediate: true },
  )
}

/** The dataset's frames, from its details and the first frame's page. */
async function openFrames(thing: TypedThing<'gallery'>): Promise<void> {
  const dataset = card.value.dataset
  try {
    details.value = await thing.run('details', { dataset })
  } catch (error) {
    failure.value = `The frames can’t be shown: ${messageOf(error)}`
    waiting.value = false
    return
  }
  frameIndex = new FrameIndex((from, wanted) =>
    thing.run('frames', { dataset, from, count: wanted }),
  )
  await draw(index.value)
}

watch(index, (at) => void draw(at))

onMounted(() => {
  dialog.value?.focus()
  open()
})

/** Goes `by` frames on, within the dataset's. */
function step(by: number): void {
  index.value = Math.min(Math.max(index.value + by, 0), Math.max(count.value - 1, 0))
}

/** A field typed in, whose keys are its own: the arrows and Escape among them. */
const TYPED = 'input:not([type="range"]):not([type="checkbox"]), textarea'
/** A control whose arrows are its own. */
const STEPPED = 'input[type="range"]'

function key(event: KeyboardEvent): void {
  if (event.defaultPrevented || event.ctrlKey || event.altKey || event.metaKey) return
  const target = event.target instanceof Element ? event.target : null
  if (target?.closest(TYPED) != null) return
  const arrows = target?.closest(STEPPED) == null
  const view = zoom.value
  switch (event.key) {
    case 'Escape':
      emit('close')
      break
    case '+':
    case '=':
      view?.zoomIn()
      break
    case '-':
      view?.zoomOut()
      break
    case '0':
      view?.fit()
      break
    case ',':
      step(-1)
      break
    case '.':
      step(1)
      break
    case 'ArrowLeft':
    case 'ArrowRight':
    case 'ArrowUp':
    case 'ArrowDown': {
      if (!arrows) return
      const dx = event.key === 'ArrowLeft' ? PAN : event.key === 'ArrowRight' ? -PAN : 0
      const dy = event.key === 'ArrowUp' ? PAN : event.key === 'ArrowDown' ? -PAN : 0
      view?.pan(dx, dy)
      break
    }
    default:
      return
  }
  event.preventDefault()
}
</script>

<template>
  <div
    ref="dialog"
    class="viewer"
    role="dialog"
    :aria-labelledby="titleId"
    tabindex="-1"
    @keydown="key"
  >
    <header class="bar">
      <h2 :id="titleId" class="title">{{ card.name }}</h2>
      <p v-if="frames" class="said" aria-live="polite">{{ said }}</p>
      <span class="grow" />
      <span class="scale" aria-hidden="true">{{ scale }}</span>
      <ToolButton :drawing="GALLERY_ICONS.zoomOut" label="Zoom out" @click="zoom?.zoomOut()" />
      <ToolButton :drawing="GALLERY_ICONS.zoomIn" label="Zoom in" @click="zoom?.zoomIn()" />
      <ToolButton :drawing="GALLERY_ICONS.fit" label="Show all of it" @click="zoom?.fit()" />
      <IconButton icon="close" label="Close the viewer" @click="emit('close')" />
    </header>
    <ZoomPan ref="zoom" class="surface" :picture="picture">
      <img
        v-if="source?.kind === 'image'"
        :src="imageSource"
        :alt="alt"
        draggable="false"
        @load="loaded"
        @error="broke"
      />
      <canvas v-else-if="source?.kind === 'pixels'" ref="canvas" role="img" :aria-label="alt" />
    </ZoomPan>
    <div v-if="viewer === 'deep_zoom'" class="message">
      <p>Deep zoom isn’t here yet: it comes with a later release.</p>
    </div>
    <div v-else-if="failure !== undefined" class="message" role="alert">
      <p>{{ failure }}</p>
    </div>
    <div v-else-if="waiting" class="message" role="status">
      <p>Loading…</p>
    </div>
    <footer v-if="frames && count > 1" class="foot">
      <ToolButton
        :drawing="playing ? GALLERY_ICONS.pause : GALLERY_ICONS.play"
        :label="playing ? 'Pause' : 'Play the frames'"
        @click="playing ? pause() : play()"
      />
      <Slider v-model="index" class="frame" label="Frame" :min="0" :max="count - 1" :text="said" />
      <Field label="Each for" class="inline">
        <NumberField v-model="seconds" :min="0.05" :max="60" :step="0.1" unit="s" />
      </Field>
      <Field label="Loop" class="inline">
        <Switch v-model="loop" />
      </Field>
    </footer>
  </div>
</template>

<style scoped>
.viewer {
  position: absolute;
  inset: 0;
  z-index: 2;
  display: grid;
  grid-template-rows: auto minmax(0, 1fr) auto;
  background: var(--surface-pane);
}

.viewer:focus {
  outline: none;
}

.bar,
.foot {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  padding: var(--space-2) var(--space-4);
  border-block-end: var(--hairline) solid var(--line-hairline);
  background: var(--surface-raised);
}

.foot {
  grid-row: 3;
  border-block-start: var(--hairline) solid var(--line-hairline);
  border-block-end: none;
}

.title {
  margin: 0;
  overflow: hidden;
  font-size: var(--font-size-title);
  text-overflow: ellipsis;
  white-space: nowrap;
}

.said,
.scale {
  margin: 0;
  color: var(--text-muted);
  white-space: nowrap;
}

.scale {
  min-inline-size: 3.5rem;
  text-align: end;
}

.grow {
  flex: 1;
}

.surface {
  grid-row: 2;
  grid-column: 1;
}

.message {
  display: grid;
  grid-row: 2;
  grid-column: 1;
  place-items: center;
  padding: var(--space-6);
  pointer-events: none;
}

.message p {
  max-inline-size: 32rem;
  margin: 0;
  padding: var(--space-3) var(--space-4);
  border: var(--hairline) solid var(--line-hairline);
  border-radius: var(--radius-raised);
  background: var(--surface-raised);
  box-shadow: var(--shadow-float);
  pointer-events: auto;
}

.frame {
  flex: 1;
  min-inline-size: 8rem;
}

.inline {
  display: flex;
  align-items: center;
  gap: var(--space-2);
}

.inline :deep(.number) {
  inline-size: 6rem;
}
</style>
