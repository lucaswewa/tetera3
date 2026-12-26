<script setup lang="ts">
// A dataset's card in the Gallery (P1.27), after microscope's `web/src/gallery/GalleryCard.vue`:
// a box to select it by; its thumbnail, which opens the viewer, or its card type's symbol where
// it has none; its name; what the card tells of its state; and its fields. At its foot, its
// downloads, the secondary ones behind a disclosure; its card's actions; and Delete. With
// thumbnails only, the card is its box, its thumbnail, its name and when it was begun. The page
// asks before what can't be undone: the card only says what was pressed. On a microscope that asks
// for its token, the thumbnail and the downloads are fetched with it (P2.22, ADR-0033), and a
// download says that it downloads, held whole in the browser until it is saved, or that it failed.
import { computed, ref, useId, watch } from 'vue'
import { messageOf, useDownloads, useImageSource } from '../../api'
import Button from '../../ui/Button.vue'
import Icon from '../../ui/Icon.vue'
import {
  downloadsOf,
  fieldText,
  formatTime,
  resolve,
  viewable,
  type CardAction,
  type CardType,
  type Entry,
} from './cards'
import DrawnIcon from './DrawnIcon.vue'
import { GALLERY_ICONS, symbol } from './icons'
import ToolButton from './ToolButton.vue'

const props = withDefaults(
  defineProps<{
    entry: Entry
    /** The client's root, which the entry's links are under. */
    root: URL
    /** Its card type, for its symbol and title, if it is known. */
    type?: CardType | undefined
    thumbnailsOnly?: boolean
    selected?: boolean
    /** Something is under way: nothing more can be started. */
    busy?: boolean
  }>(),
  { type: undefined, thumbnailsOnly: false, selected: false, busy: false },
)
const emit = defineEmits<{
  select: [selected: boolean]
  view: []
  remove: []
  action: [action: CardAction]
}>()

const titleId = useId()
const card = computed(() => props.entry.card)
const drawing = computed(() => symbol(props.type?.icon ?? ''))
const thumbnail = computed(() =>
  props.entry.links.thumbnail == null
    ? undefined
    : resolve(props.entry.links.thumbnail, props.root),
)
/** The thumbnail failed to load: the symbol is shown instead, until it changes. */
const broken = ref(false)
watch(thumbnail, () => (broken.value = false))
const thumbnailSource = useImageSource(thumbnail, { failed: () => (broken.value = true) })
const files = useDownloads()
const downloads = computed(() => downloadsOf(props.entry, props.root))
const primary = computed(() => downloads.value.filter((download) => !download.secondary))
const secondary = computed(() => downloads.value.filter((download) => download.secondary))
const canView = computed(() => viewable(props.entry))

function view() {
  if (canView.value) emit('view')
}
</script>

<template>
  <article
    class="card"
    :class="{ small: thumbnailsOnly, chosen: selected }"
    :aria-labelledby="titleId"
  >
    <div class="top">
      <label class="select">
        <input
          type="checkbox"
          :checked="selected"
          :aria-label="`Select ${card.name}`"
          @change="emit('select', ($event.target as HTMLInputElement).checked)"
        />
      </label>
      <span v-if="type !== undefined && !thumbnailsOnly" class="type">
        <DrawnIcon :drawing="drawing" />{{ type.title }}
      </span>
    </div>
    <component
      :is="canView ? 'button' : 'div'"
      class="picture"
      :type="canView ? 'button' : undefined"
      :aria-label="canView ? `View ${card.name}` : undefined"
      @click="view"
    >
      <img
        v-if="thumbnailSource !== undefined && !broken"
        :src="thumbnailSource"
        alt=""
        loading="lazy"
        @error="broken = true"
      />
      <DrawnIcon v-else :drawing="drawing" large />
    </component>
    <h2 :id="titleId" class="name">{{ card.name }}</h2>
    <ul v-if="card.messages.length > 0" class="messages">
      <li v-for="(message, i) in card.messages" :key="i" :class="message.level">
        <Icon :name="message.level" />{{ message.text }}
      </li>
    </ul>
    <p v-if="thumbnailsOnly" class="taken">
      <time :datetime="card.created">{{ formatTime(card.created) }}</time>
    </p>
    <template v-else>
      <dl v-if="card.fields.length > 0" class="fields">
        <div v-for="field in card.fields" :key="field.label" class="field">
          <dt>{{ field.label }}</dt>
          <dd>
            <time v-if="field.value.type === 'time'" :datetime="field.value.value">{{
              fieldText(field)
            }}</time>
            <template v-else>{{ fieldText(field) }}</template>
          </dd>
        </div>
      </dl>
      <div class="foot">
        <a
          v-for="download in primary"
          :key="download.label"
          class="button outlined"
          :href="download.href"
          download
          @click="files.save($event, download.href)"
        >
          <DrawnIcon :drawing="GALLERY_ICONS.download" />{{ download.label }}
        </a>
        <details v-if="secondary.length > 0" class="more">
          <summary class="button bare">More downloads</summary>
          <ul class="list">
            <li v-for="download in secondary" :key="download.label">
              <a :href="download.href" download @click="files.save($event, download.href)">{{
                download.label
              }}</a>
            </li>
          </ul>
        </details>
        <Button
          v-for="action in card.actions"
          :key="action.label"
          :label="action.label"
          :kind="action.secondary ? 'bare' : 'outlined'"
          :disabled="busy"
          @click="emit('action', action)"
        />
        <span class="spacer" />
        <ToolButton
          :drawing="GALLERY_ICONS.delete"
          :label="`Delete ${card.name}`"
          kind="danger"
          :disabled="busy"
          @click="emit('remove')"
        />
      </div>
      <p v-if="files.saving.value" class="saving" role="status">Downloading…</p>
      <p v-else-if="files.failure.value !== undefined" class="failed" role="alert">
        The download failed: {{ messageOf(files.failure.value) }}
      </p>
    </template>
  </article>
</template>

<style scoped src="../../ui/button.css"></style>
<style scoped>
.card {
  display: flex;
  flex-direction: column;
  gap: var(--space-2);
  min-inline-size: 0;
  padding: var(--space-3);
  border: var(--hairline) solid var(--line-hairline);
  border-radius: var(--radius-raised);
  background: var(--surface-raised);
  box-shadow: var(--shadow-card);
}

.card.chosen {
  border-color: var(--accent-text);
  box-shadow: inset 0 0 0 var(--hairline) var(--accent-text);
}

.top {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  min-block-size: var(--control-least);
}

/* The box's target: the least a target may be, around the browser's own box. */
.select {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  inline-size: var(--control-least);
  block-size: var(--control-least);
  cursor: pointer;
}

.select input {
  inline-size: var(--checkbox);
  block-size: var(--checkbox);
  margin: 0;
  accent-color: var(--accent-fill);
  cursor: pointer;
}

.type {
  display: inline-flex;
  align-items: center;
  gap: var(--space-1);
  color: var(--text-muted);
  font-size: var(--font-size-small);
}

.picture {
  display: grid;
  place-items: center;
  inline-size: 100%;
  aspect-ratio: 4 / 3;
  overflow: hidden;
  padding: 0;
  border: var(--hairline) solid var(--line-hairline);
  border-radius: var(--radius-control);
  background: var(--surface-pane);
  color: var(--text-muted);
  font: inherit;
}

button.picture {
  cursor: zoom-in;
}

button.picture:hover {
  border-color: var(--line-clear);
}

.picture img {
  inline-size: 100%;
  block-size: 100%;
  object-fit: contain;
}

.name {
  margin: 0;
  overflow: hidden;
  font-size: var(--font-size-body);
  font-weight: var(--weight-semibold);
  text-overflow: ellipsis;
  white-space: nowrap;
}

.messages {
  display: grid;
  gap: var(--space-1);
  margin: 0;
  padding: 0;
  list-style: none;
  font-size: var(--font-size-small);
}

.messages li {
  display: flex;
  align-items: flex-start;
  gap: var(--space-1);
}

.messages .warning :deep(.icon) {
  color: var(--warning);
}

.messages .info :deep(.icon) {
  color: var(--accent-text);
}

.taken {
  margin: 0;
  color: var(--text-muted);
  font-size: var(--font-size-small);
}

.fields {
  display: grid;
  gap: var(--space-1);
  margin: 0;
  font-size: var(--font-size-small);
}

.field {
  display: grid;
  grid-template-columns: minmax(0, 2fr) minmax(0, 3fr);
  gap: var(--space-2);
}

.field dt {
  color: var(--text-muted);
}

.field dd {
  margin: 0;
  overflow-wrap: anywhere;
}

.foot {
  display: flex;
  flex-wrap: wrap;
  align-items: flex-start;
  gap: var(--space-2);
  margin-block-start: auto;
  padding-block-start: var(--space-2);
}

a.button {
  text-decoration: none;
}

.spacer {
  flex: 1;
}

.more {
  position: relative;
}

.more summary {
  list-style: none;
}

.more summary::-webkit-details-marker {
  display: none;
}

.list {
  position: absolute;
  inset-block-start: calc(100% + var(--space-1));
  inset-inline-start: 0;
  z-index: 1;
  display: grid;
  min-inline-size: 12rem;
  margin: 0;
  padding: var(--space-1) 0;
  border: var(--hairline) solid var(--line-hairline);
  border-radius: var(--radius-raised);
  background: var(--surface-raised);
  box-shadow: var(--shadow-float);
  list-style: none;
}

.list a {
  display: flex;
  align-items: center;
  min-block-size: var(--control-compact);
  padding: 0 var(--space-3);
  color: var(--accent-text);
}

.list a:hover {
  background: var(--surface-hover);
}

.small .picture {
  aspect-ratio: 1;
}

/* A download fetched with the token: under way, or failed. */
.saving,
.failed {
  margin: 0;
  font-size: var(--font-size-small);
}

.saving {
  color: var(--text-muted);
}

.failed {
  color: var(--danger);
}
</style>
