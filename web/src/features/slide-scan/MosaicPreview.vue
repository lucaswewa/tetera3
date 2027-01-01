<script setup lang="ts">
// A scan's live mosaic (P4.07), after microscope's SlideScanPage.vue's preview, beside the pane in
// the live image's place: the service's drawing of every image the scan has taken (P4.05),
// growing as it goes, each tile outlined and its site numbered over it, the outlines turned off
// and on by a switch kept in the browser. How many images it has taken in is said under it, and
// to those who can't see it; the outlines are only drawn, as the caption says what they show.
import { computed } from 'vue'
import Field from '../../ui/Field.vue'
import Switch from '../../ui/Switch.vue'
import type { MosaicPicture } from './mosaic'
import { useSlideScanPreferences } from './preferences'
import { counted, type Outline } from './scan'

const props = defineProps<{
  picture: MosaicPicture
  /** Its outline, where it has been read. */
  outline?: Outline | undefined
  /** The scan's name, if it is known. */
  name?: string | undefined
  /** Why it couldn't be read again, the last time it was asked, if it couldn't. */
  unread?: string | undefined
}>()

const preferences = useSlideScanPreferences()

/** What it shows: its images, and whether the scan has finished. */
const caption = computed(() => {
  const drawn = `${counted(props.picture.frames, 'image')} drawn`
  return props.outline?.finished === true ? `${drawn}: the scan has finished` : drawn
})
const alt = computed(() => `${props.name ?? 'The scan'}’s mosaic: ${caption.value}`)
/** Its tiles, once its outline is the picture's. */
const tiles = computed(() => {
  const outline = props.outline
  return outline !== undefined && outline.frames === props.picture.frames ? outline.tiles : []
})
</script>

<template>
  <figure class="mosaic">
    <div class="picture">
      <div class="frame">
        <img :src="picture.src" :alt="alt" />
        <svg
          v-if="preferences.outlines && outline !== undefined && tiles.length > 0"
          class="outlines"
          :viewBox="`0 0 ${outline.width} ${outline.height}`"
          preserveAspectRatio="xMidYMid meet"
          aria-hidden="true"
          data-outlines
        >
          <g v-for="tile in tiles" :key="tile.frame">
            <rect
              :x="tile.x"
              :y="tile.y"
              :width="tile.width"
              :height="tile.height"
              vector-effect="non-scaling-stroke"
            />
            <text
              :x="tile.x + tile.width / 2"
              :y="tile.y + tile.height / 2"
              :font-size="Math.min(tile.width, tile.height) / 5"
            >
              {{ (tile.site ?? tile.frame) + 1 }}
            </text>
          </g>
        </svg>
      </div>
    </div>
    <figcaption>
      <span class="drawn">{{ caption }}</span>
      <span v-if="unread !== undefined" class="unread"
        >It couldn’t be read again: {{ unread }}</span
      >
      <Field label="Outline its tiles" class="toggle">
        <Switch v-model="preferences.outlines" />
      </Field>
    </figcaption>
  </figure>
</template>

<style scoped>
.mosaic {
  display: flex;
  flex-direction: column;
  block-size: 100%;
  margin: 0;
  background: var(--surface-page);
}

.picture {
  position: relative;
  flex: 1;
  min-block-size: 0;
}

/* The picture and its outlines fill the same box, each fitted in it the same way. */
.frame {
  position: absolute;
  inset: var(--space-3);
}

img,
.outlines {
  position: absolute;
  inset: 0;
  inline-size: 100%;
  block-size: 100%;
}

img {
  object-fit: contain;
}

.outlines {
  pointer-events: none;
}

.outlines rect {
  fill: none;
  stroke: var(--accent-fill);
  stroke-width: 2;
}

.outlines text {
  fill: var(--accent-fill);
  stroke: var(--surface-page);
  stroke-width: 0.06em;
  paint-order: stroke;
  font-weight: 600;
  text-anchor: middle;
  dominant-baseline: central;
}

figcaption {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-2) var(--space-4);
  align-items: center;
  padding: var(--space-2) var(--space-4);
  border-block-start: var(--hairline) solid var(--line-hairline);
  color: var(--text-muted);
  font-size: var(--font-size-small);
  font-variant-numeric: tabular-nums;
}

.drawn {
  flex: 1;
}

.unread {
  color: var(--danger);
}
</style>
