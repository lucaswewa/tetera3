<script setup lang="ts">
// The Gallery's viewer (P1.27, P4.09), after microscope's `web/src/gallery/ImageViewer.vue`, over
// the tab, which it hides from the keyboard and a screen reader while it is open. It shows what
// the dataset's card type says: a picture; its frames, one at a time, each its preview or, with
// none, its raw pixels drawn here (raw.ts), to zoom and pan (ZoomPan); or a deep-zoom picture,
// its tiles fetched as its view wants them (P4.09, `../viewer`). A dataset of frames plays them
// (playback.ts), says each sequence frame's time from its record, and fetches the next two frames
// ahead once one is shown (ahead.ts).
//
// Every picture has its looks, brightness, contrast and saturation from 0 to 200 %, on the screen
// alone, with a reset (looks.ts); and the viewer can fill the screen (fullscreen.ts).
//
// Its keys: + and − zoom, 0 shows all of it, the arrows pan, comma and full stop go to the
// frame before and the next, f fills the screen or stops, and Escape leaves full screen, or
// closes the viewer.
//
// On a microscope that asks for its token, a picture is fetched with it (P2.22, ADR-0033), and
// shown from an object URL; one that can't be fetched is said as one that couldn't be loaded.
import {
  computed,
  defineAsyncComponent,
  nextTick,
  onBeforeUnmount,
  onMounted,
  reactive,
  ref,
  shallowRef,
  useId,
  useTemplateRef,
  watch,
} from 'vue'
import { messageOf, useConnectionStore, useImageSource, useThing, type TypedThing } from '../../api'
import Button from '../../ui/Button.vue'
import Field from '../../ui/Field.vue'
import IconButton from '../../ui/IconButton.vue'
import NumberField from '../../ui/NumberField.vue'
import Slider from '../../ui/Slider.vue'
import Switch from '../../ui/Switch.vue'
import type { Size as DeepSize } from '../viewer'
import { FramesAhead } from './ahead'
import { elapsedOf, resolve, sinceStart, type Details, type Entry } from './cards'
import { FrameIndex } from './frames'
import { useFullScreen } from './fullscreen'
import { GALLERY_ICONS } from './icons'
import { AS_IT_IS, LEAST_LOOK, LOOKS, MOST_LOOK, asItIs, filterOf } from './looks'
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

/** The deep-zoom picture: its code, OpenSeadragon's with it, fetched once one is viewed. */
const DeepZoom = defineAsyncComponent(() => import('../viewer/DeepZoom.vue'))

/** What the viewer's buttons and keys call: ZoomPan's, or the deep-zoom picture's. */
interface Zooming {
  fit(): void
  zoomIn(): void
  zoomOut(): void
  pan(dx: number, dy: number): void
  readonly view: { readonly scale: number }
}

const connection = useConnectionStore()
const gallery = useThing('gallery')
const titleId = useId()
const looksId = useId()
const dialog = useTemplateRef<HTMLElement>('dialog')
const zoom = useTemplateRef<Zooming>('zoom')
const canvas = useTemplateRef<HTMLCanvasElement>('canvas')
const {
  offered,
  full,
  filling,
  toggle: toggleFullScreen,
  leave: leaveFullScreen,
} = useFullScreen(() => dialog.value)

const card = computed(() => props.entry.card)
const viewer = computed(() => card.value.viewer.type)
/** A deep-zoom picture's descriptor, where the card's viewer links it. */
const descriptor = computed(() => {
  const link = props.entry.links.viewer
  return viewer.value === 'deep_zoom' && link != null ? resolve(link, props.root) : undefined
})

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

/** The picture's looks, as it is when the viewer opens. */
const looks = reactive({ ...AS_IT_IS })
const filter = computed(() => filterOf(looks))

const details = shallowRef<Details>()
const index = ref(0)
const count = computed(() => Math.max(props.entry.frames, details.value?.dataset.frames ?? 0))
const frames = computed(() => viewer.value === 'frames')
const { playing, seconds, loop, play, pause, shown } = usePlayback(index, () => count.value)
let frameIndex: FrameIndex | undefined
/** The frame whose record was read last, and when it was taken, if its record says. */
const taken = shallowRef<{ index: number; elapsed: number | undefined }>()

/** The next two frames, fetched once a frame is shown: its preview, or its raw pixels. */
const ahead = new FramesAhead(async (at, signal) => {
  const item = await frameIndex?.item(at)
  if (item === undefined || signal.aborted) return
  const preview = item.preview != null
  await connection.client.call(
    new URL(item.preview ?? item.raw, props.root),
    { accept: preview ? 'image/*' : 'application/octet-stream', signal },
    (response) => response.arrayBuffer(),
  )
})
onBeforeUnmount(() => ahead.close())

const time = computed(() => {
  const known = taken.value
  return known?.index === index.value && known.elapsed !== undefined
    ? sinceStart(known.elapsed)
    : undefined
})
const said = computed(() => {
  if (!frames.value) return card.value.name
  const at = `Frame ${index.value + 1} of ${count.value}`
  return time.value === undefined ? at : `${at}, at ${time.value}`
})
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
    taken.value = { index: at, elapsed: elapsedOf(item) }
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

/** What is drawn has been: the next frame follows, if it plays, and the next two are fetched. */
function finished(at: number): void {
  waiting.value = false
  if (!frames.value) return
  shown(at)
  ahead.shown(at, count.value)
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

/** The deep-zoom picture is shown, at its size; or it can't be, as it has said. */
function deepShown(size: DeepSize | undefined): void {
  if (size !== undefined) waiting.value = false
}

/** What the deep-zoom picture couldn't have: the picture, or a tile of it. */
function deepFailed(why: string): void {
  failure.value = why
  waiting.value = false
}

/** Opens what the viewer shows: at once for a picture, once the gallery is known for frames. */
function open(): void {
  const link = props.entry.links.viewer
  if (viewer.value === 'image' || viewer.value === 'deep_zoom') {
    if (link == null) {
      failure.value = 'The picture can’t be shown: the dataset has none'
      waiting.value = false
    } else if (viewer.value === 'image') {
      source.value = { kind: 'image', src: resolve(link, props.root), index: 0 }
    }
    // A deep-zoom picture opens itself, and says when it is shown.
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

/** The picture as it is again. */
function reset(): void {
  Object.assign(looks, AS_IT_IS)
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
      // A browser that leaves full screen on Escape itself doesn't tell the page so.
      if (filling()) void leaveFullScreen()
      else emit('close')
      break
    case 'f':
    case 'F':
      if (!offered) return
      void toggleFullScreen()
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
      <ToolButton
        v-if="offered"
        :drawing="full ? GALLERY_ICONS.leaveFullScreen : GALLERY_ICONS.fullScreen"
        :label="full ? 'Leave full screen' : 'Full screen'"
        @click="toggleFullScreen()"
      />
      <IconButton icon="close" label="Close the viewer" @click="emit('close')" />
    </header>
    <DeepZoom
      v-if="descriptor !== undefined"
      ref="zoom"
      class="surface"
      :src="descriptor"
      :label="`${card.name}, in deep zoom`"
      :filter="filter"
      @shown="deepShown"
      @failed="deepFailed"
    />
    <ZoomPan v-else ref="zoom" class="surface" :picture="picture">
      <img
        v-if="source?.kind === 'image'"
        :src="imageSource"
        :alt="alt"
        :style="{ filter }"
        draggable="false"
        @load="loaded"
        @error="broke"
      />
      <canvas
        v-else-if="source?.kind === 'pixels'"
        ref="canvas"
        role="img"
        :aria-label="alt"
        :style="{ filter }"
      />
    </ZoomPan>
    <div v-if="failure !== undefined" class="message" role="alert">
      <p>{{ failure }}</p>
    </div>
    <div v-else-if="waiting" class="message" role="status">
      <p>Loading…</p>
    </div>
    <footer class="foot">
      <div v-if="frames && count > 1" class="row">
        <ToolButton
          :drawing="playing ? GALLERY_ICONS.pause : GALLERY_ICONS.play"
          :label="playing ? 'Pause' : 'Play the frames'"
          @click="playing ? pause() : play()"
        />
        <Slider
          v-model="index"
          class="frame"
          label="Frame"
          :min="0"
          :max="count - 1"
          :text="said"
        />
        <Field label="Each for" class="inline">
          <NumberField v-model="seconds" :min="0.05" :max="60" :step="0.1" unit="s" />
        </Field>
        <Field label="Loop" class="inline">
          <Switch v-model="loop" />
        </Field>
      </div>
      <div class="row" role="group" :aria-labelledby="looksId">
        <span :id="looksId" class="looks">Looks</span>
        <Field v-for="look in LOOKS" :key="look.key" :label="look.label" class="inline look">
          <Slider
            v-model="looks[look.key]"
            :min="LEAST_LOOK"
            :max="MOST_LOOK"
            :text="`${looks[look.key]}%`"
          />
          <span class="percent" aria-hidden="true">{{ looks[look.key] }}%</span>
        </Field>
        <Button label="Reset the looks" kind="bare" :disabled="asItIs(looks)" @click="reset" />
      </div>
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

.bar {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  padding: var(--space-2) var(--space-4);
  border-block-end: var(--hairline) solid var(--line-hairline);
  background: var(--surface-raised);
}

.foot {
  display: grid;
  grid-row: 3;
  gap: var(--space-2);
  padding: var(--space-2) var(--space-4);
  border-block-start: var(--hairline) solid var(--line-hairline);
  background: var(--surface-raised);
}

.row {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-2) var(--space-4);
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

.looks {
  font-weight: var(--weight-semibold);
}

.look {
  flex: 1 1 12rem;
  min-inline-size: 0;
}

.look :deep(.slider) {
  flex: 1;
  min-inline-size: 5rem;
}

.look :deep(.label) {
  font-weight: normal;
}

.percent {
  min-inline-size: 3rem;
  color: var(--text-muted);
  font-variant-numeric: tabular-nums;
  text-align: end;
}
</style>
