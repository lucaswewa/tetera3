<script setup lang="ts">
// The Gallery tab (P1.27), after microscope's `web/src/gallery/GalleryPage.vue`: the datasets
// the store holds, a page of cards at a time, the newest first, read again as the store changes.
// Its bar says what the page shows, and holds what the selection offers, the cards' look, a
// refresh and the sidebar's switch. The sidebar filters the cards by their type, says how many a
// page holds, and deletes every dataset of the types shown. A card's picture opens the viewer
// over the tab. Before anything that can't be undone, it asks.
//
// The dataset viewed is its `dataset` (P4.09), which the tab's view binds to its path,
// `#/gallery/<dataset>`: a card's picture names its dataset, and so does a link from another tab,
// such as the Sequence tab's; closing the viewer names none, and Back does too.
//
// Its keys, while it is shown: r reads it again, t shows thumbnails only or the details, and
// [ and ] go to the page before and the next.
import { computed, nextTick, onBeforeUnmount, shallowRef, useId, useTemplateRef, watch } from 'vue'
import { useConnectionStore } from '../../api'
import { useShortcut } from '../../app/shortcuts'
import Button from '../../ui/Button.vue'
import Field from '../../ui/Field.vue'
import Notice from '../../ui/Notice.vue'
import Select from '../../ui/Select.vue'
import { type BulkAction, type CardAction, type Entry } from './cards'
import ConfirmDialog from './ConfirmDialog.vue'
import DrawnIcon from './DrawnIcon.vue'
import GalleryCard from './GalleryCard.vue'
import GalleryPages from './GalleryPages.vue'
import { useGallery } from './gallery'
import { GALLERY_ICONS, symbol } from './icons'
import ImageViewer from './ImageViewer.vue'
import { PER_PAGE, showing } from './pages'
import { useGalleryPreferences } from './preferences'
import ToolButton from './ToolButton.vue'

const connection = useConnectionStore()
const preferences = useGalleryPreferences()
const gallery = useGallery()
const { cardTypes, listed, page, pages, selected, working, notices } = gallery

const titleId = useId()
const filterId = useId()
const heading = useTemplateRef<HTMLElement>('heading')
const root = computed(() => connection.client.root)
const entries = computed(() => listed.value?.entries ?? [])
const said = computed(() =>
  listed.value === undefined
    ? ''
    : showing(listed.value.offset, listed.value.entries.length, listed.value.total),
)
const perPage = computed({
  get: () => String(preferences.perPage),
  set: (text: string) => {
    preferences.perPage = PER_PAGE.find((count) => String(count) === text) ?? preferences.perPage
  },
})
const PER_PAGE_OPTIONS = PER_PAGE.map((count) => ({ value: String(count), label: String(count) }))

function typeOf(entry: Entry) {
  return cardTypes.value?.find((type) => type.name === entry.card.card_type)
}

/** What is asked before it is done. */
interface Asked {
  readonly title: string
  readonly question: string
  readonly confirm: string
  readonly danger: boolean
  readonly lines: readonly string[]
  readonly run: () => Promise<void>
}
const asked = shallowRef<Asked>()
const asking = computed({
  get: () => asked.value !== undefined,
  set: (open: boolean) => {
    if (!open) asked.value = undefined
  },
})

/** Asks `question` first, if there is one, then does `run`. */
function ask(question: Omit<Asked, 'question'> & { question?: string | null | undefined }) {
  if (question.question == null) void after(question.run)
  else asked.value = { ...question, question: question.question }
}

function confirmed() {
  const run = asked.value?.run
  if (run !== undefined) void after(run)
}

/** Does `run`; then, if the focus was on what has gone, gives it to the tab's heading. */
async function after(run: () => Promise<void>) {
  await run()
  await nextTick()
  const focused = document.activeElement
  if (focused === null || focused === document.body || !focused.isConnected) heading.value?.focus()
}

function remove(entry: Entry) {
  ask({
    title: `Delete ${entry.card.name}`,
    question: 'Delete this dataset? It can’t be got back.',
    confirm: 'Delete',
    danger: true,
    lines: [],
    run: () => gallery.remove(entry),
  })
}

function runAction(entry: Entry, action: CardAction) {
  ask({
    title: action.label,
    question: action.confirm,
    confirm: action.label,
    danger: false,
    lines: [entry.card.name],
    run: () => gallery.runAction(entry, action),
  })
}

function runBulk(action: BulkAction) {
  const count = selected.value.size
  ask({
    title: `${action.label} ${count === 1 ? 'one dataset' : `${count} datasets`}`,
    question: action.confirm,
    confirm: action.label,
    danger: action.action.startsWith('delete'),
    lines: [],
    run: () => gallery.runBulk(action),
  })
}

function deleteAll() {
  const titles = gallery.choices.value.flatMap((choice) => (choice.shown ? [choice.title] : []))
  const total = listed.value?.total
  ask({
    title: 'Delete all',
    question:
      total === undefined
        ? 'Delete every dataset of the types shown? They can’t be got back.'
        : `Delete every dataset of the types shown, ${total} in all? They can’t be got back.`,
    confirm: 'Delete all',
    danger: true,
    lines: titles,
    run: () => gallery.deleteAll(),
  })
}

/** The dataset viewed, by its ID: the page's own, unless its view binds it to the path. */
const dataset = defineModel<string>('dataset')
const viewing = shallowRef<Entry>()
let viewOpener: HTMLElement | null = null
/** Finding the dataset the path names, until another is named. */
let finding: AbortController | undefined

function view(entry: Entry) {
  viewOpener = document.activeElement instanceof HTMLElement ? document.activeElement : null
  viewing.value = entry
  dataset.value = entry.card.dataset
}

function closeViewer() {
  dataset.value = undefined
}

/** The viewer shows dataset `id`, or closes for none. */
async function follow(id: string | undefined): Promise<void> {
  finding?.abort()
  finding = undefined
  if (id === undefined) return closed()
  if (viewing.value?.card.dataset === id) return
  const mine = (finding = new AbortController())
  const found = await gallery.toView(id, mine.signal)
  if (mine.signal.aborted) return
  finding = undefined
  if (found === undefined) {
    // What kept it was told: the path names none again.
    dataset.value = undefined
    return
  }
  // Opened by its path, it gives the focus to the tab's heading as it closes.
  if (viewing.value === undefined) viewOpener = null
  viewing.value = found
}
watch(dataset, (id) => void follow(id), { immediate: true })
onBeforeUnmount(() => finding?.abort())

async function closed() {
  if (viewing.value === undefined) return
  viewing.value = undefined
  await nextTick()
  if (viewOpener?.isConnected === true) viewOpener.focus()
  else heading.value?.focus()
  viewOpener = null
}

// The dataset viewed, as the page reads it again: its frames, as they are written.
watch(listed, (now) => {
  const shown = viewing.value
  const fresh = now?.entries.find((entry) => entry.card.dataset === shown?.card.dataset)
  if (shown !== undefined && fresh !== undefined) viewing.value = fresh
})

function goBy(by: number) {
  page.value = Math.min(Math.max(page.value + by, 1), pages.value)
}

/** A key's shortcut, unless the viewer is open. */
const unlessViewing = (run: () => void) => () => {
  if (viewing.value === undefined) run()
}
useShortcut(
  {
    keys: 'r',
    description: 'Read the gallery again',
    group: 'Gallery',
    run: unlessViewing(() => void gallery.refresh()),
  },
  {
    keys: 't',
    description: 'Show the cards as thumbnails, or with their details',
    group: 'Gallery',
    run: unlessViewing(() => (preferences.thumbnailsOnly = !preferences.thumbnailsOnly)),
  },
  {
    keys: '[',
    description: 'The page before',
    group: 'Gallery',
    run: unlessViewing(() => goBy(-1)),
  },
  { keys: ']', description: 'The next page', group: 'Gallery', run: unlessViewing(() => goBy(1)) },
)
</script>

<template>
  <section class="gallery" :aria-labelledby="titleId">
    <div class="content" :inert="viewing !== undefined">
      <header class="bar">
        <h1 :id="titleId" ref="heading" class="title" tabindex="-1">Gallery</h1>
        <p class="showing" role="status">{{ said }}</p>
        <span class="grow" />
        <template v-if="selected.size > 0">
          <p class="count">{{ selected.size }} selected</p>
          <Button
            v-for="action in gallery.bulkActions.value"
            :key="`${action.thing}.${action.action}`"
            :label="action.label"
            :kind="action.action.startsWith('delete') ? 'danger' : 'outlined'"
            :disabled="working"
            @click="runBulk(action)"
          />
          <Button label="Clear the selection" kind="bare" @click="gallery.clearSelection()" />
        </template>
        <Button
          v-else-if="entries.length > 0"
          label="Select this page"
          kind="bare"
          @click="gallery.selectPage()"
        />
        <ToolButton
          :drawing="preferences.thumbnailsOnly ? GALLERY_ICONS.details : GALLERY_ICONS.thumbnails"
          :label="preferences.thumbnailsOnly ? 'Show the cards’ details' : 'Show thumbnails only'"
          @click="preferences.thumbnailsOnly = !preferences.thumbnailsOnly"
        />
        <ToolButton
          :drawing="GALLERY_ICONS.refresh"
          label="Read the gallery again"
          @click="gallery.refresh()"
        />
        <ToolButton
          :drawing="preferences.sidebar ? GALLERY_ICONS.sidebarClose : GALLERY_ICONS.sidebarOpen"
          :label="preferences.sidebar ? 'Hide the sidebar' : 'Show the sidebar'"
          :aria-expanded="preferences.sidebar ? 'true' : 'false'"
          :aria-controls="filterId"
          @click="preferences.sidebar = !preferences.sidebar"
        />
      </header>
      <div class="body">
        <div class="cards" :aria-busy="gallery.reading.value ? 'true' : 'false'">
          <div v-if="notices.length > 0" class="notices">
            <Notice
              v-for="notice in notices"
              :key="notice.id"
              :tone="notice.tone"
              :title="notice.title"
              live
              dismissible
              @dismiss="gallery.dismiss(notice.id)"
            >
              <p v-for="(line, i) in notice.lines" :key="i">{{ line }}</p>
            </Notice>
          </div>
          <Notice
            v-if="gallery.available.value === false"
            tone="warning"
            title="The service has no gallery"
          >
            Its datasets can’t be listed until it has.
          </Notice>
          <Notice
            v-else-if="gallery.failure.value !== undefined"
            tone="danger"
            title="The gallery couldn’t be read"
          >
            <p>{{ gallery.failure.value }}</p>
            <Button label="Try again" @click="gallery.refresh()" />
          </Notice>
          <p v-else-if="gallery.nothingShown.value" class="empty">
            No card type is shown.
            {{ preferences.sidebar ? 'Choose one beside.' : 'Show the sidebar to choose one.' }}
          </p>
          <p v-else-if="listed === undefined" class="empty">Reading the gallery…</p>
          <p v-else-if="listed.total === 0" class="empty">
            {{
              gallery.shownTypes.value.length < (cardTypes?.length ?? 0)
                ? 'No dataset of the types shown is here.'
                : 'Nothing is here yet: captures, bursts, stacks, scans and sequences will be, as they are taken.'
            }}
          </p>
          <ul
            v-if="entries.length > 0"
            class="grid"
            :class="{ small: preferences.thumbnailsOnly }"
            aria-label="Datasets"
          >
            <li v-for="entry in entries" :key="entry.card.dataset">
              <GalleryCard
                :entry="entry"
                :root="root"
                :type="typeOf(entry)"
                :thumbnails-only="preferences.thumbnailsOnly"
                :selected="selected.has(entry.card.dataset)"
                :busy="working"
                @select="gallery.select(entry.card.dataset, $event)"
                @view="view(entry)"
                @remove="remove(entry)"
                @action="runAction(entry, $event)"
              />
            </li>
          </ul>
          <GalleryPages v-if="pages > 1" v-model="page" class="pages" :count="pages" />
        </div>
        <section
          v-show="preferences.sidebar"
          :id="filterId"
          class="sidebar"
          :aria-labelledby="`${filterId}-title`"
        >
          <h2 :id="`${filterId}-title`" class="heading">Show</h2>
          <fieldset class="types">
            <legend>Card types</legend>
            <label v-for="choice in gallery.choices.value" :key="choice.title" class="type">
              <input
                type="checkbox"
                :checked="choice.shown"
                @change="
                  preferences.show(choice.names, ($event.target as HTMLInputElement).checked)
                "
              />
              <DrawnIcon :drawing="symbol(choice.icon)" />
              {{ choice.title }}
            </label>
          </fieldset>
          <Field label="Cards to a page">
            <Select v-model="perPage" :options="PER_PAGE_OPTIONS" />
          </Field>
          <div class="danger-zone">
            <Button
              label="Delete all…"
              kind="danger"
              :disabled="working || gallery.shownTypes.value.length === 0 || listed?.total === 0"
              @click="deleteAll"
            />
            <p class="hint">Every dataset of the types shown, on every page.</p>
          </div>
        </section>
      </div>
    </div>
    <ImageViewer
      v-if="viewing !== undefined"
      :key="viewing.card.dataset"
      :entry="viewing"
      :root="root"
      @close="closeViewer"
    />
    <ConfirmDialog
      v-model:open="asking"
      :title="asked?.title ?? ''"
      :question="asked?.question ?? ''"
      :confirm="asked?.confirm ?? ''"
      :danger="asked?.danger ?? true"
      @confirm="confirmed"
    >
      <ul v-if="(asked?.lines.length ?? 0) > 0" class="asked">
        <li v-for="(line, i) in asked?.lines ?? []" :key="i">{{ line }}</li>
      </ul>
    </ConfirmDialog>
  </section>
</template>

<style scoped>
.gallery {
  position: relative;
  block-size: 100%;
  overflow: hidden;
}

.content {
  display: grid;
  grid-template-rows: auto minmax(0, 1fr);
  block-size: 100%;
}

.bar {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-2);
  padding: var(--space-3) var(--space-4);
  border-block-end: var(--hairline) solid var(--line-hairline);
  background: var(--surface-raised);
}

.title {
  margin: 0;
  font-size: var(--font-size-page);
  font-weight: var(--weight-semibold);
}

.title:focus {
  outline: none;
}

.showing,
.count {
  margin: 0;
  color: var(--text-muted);
}

.count {
  color: var(--text);
  font-weight: var(--weight-semibold);
}

.grow {
  flex: 1;
}

.body {
  display: grid;
  grid-template-columns: minmax(0, 1fr) auto;
  min-block-size: 0;
}

.cards {
  display: flex;
  flex-direction: column;
  gap: var(--space-4);
  min-block-size: 0;
  overflow: auto;
  padding: var(--space-4);
}

.notices {
  display: grid;
  gap: var(--space-2);
}

.notices p {
  margin: 0;
}

.empty {
  margin: 0;
  color: var(--text-muted);
}

.grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(16rem, 1fr));
  gap: var(--space-4);
  margin: 0;
  padding: 0;
  list-style: none;
}

.grid.small {
  grid-template-columns: repeat(auto-fill, minmax(9rem, 1fr));
  gap: var(--space-3);
}

.grid > li {
  display: grid;
}

.pages {
  margin-block-start: auto;
}

.sidebar {
  display: flex;
  flex-direction: column;
  gap: var(--space-4);
  inline-size: 16rem;
  min-block-size: 0;
  overflow: auto;
  padding: var(--space-4);
  border-inline-start: var(--hairline) solid var(--line-hairline);
  background: var(--surface-raised);
}

.heading {
  margin: 0;
  font-size: var(--font-size-title);
}

.types {
  display: grid;
  gap: var(--space-1);
  margin: 0;
  padding: 0;
  border: none;
}

.types legend {
  margin-block-end: var(--space-2);
  padding: 0;
  font-weight: var(--weight-semibold);
}

.type {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  min-block-size: var(--control-compact);
  cursor: pointer;
}

.type input {
  inline-size: var(--checkbox);
  block-size: var(--checkbox);
  margin: 0;
  accent-color: var(--accent-fill);
  cursor: pointer;
}

.danger-zone {
  display: grid;
  gap: var(--space-2);
  margin-block-start: auto;
  padding-block-start: var(--space-4);
  border-block-start: var(--hairline) solid var(--line-hairline);
}

.hint {
  margin: 0;
  color: var(--text-muted);
  font-size: var(--font-size-small);
}

.asked {
  margin: 0;
  padding-inline-start: var(--space-6);
}
</style>
