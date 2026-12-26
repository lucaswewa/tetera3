<script setup lang="ts">
// The Logging tab (P1.21), after microscope's `web/src/logging/LoggingPage.vue`: the server's log,
// the newest first, in groups of related records, ten groups to a page. Each group shows its most
// severe level, what it is, when it began and how many records it has, and opens to show them:
// each record's time, level and message, its target where the group is an invocation's, and its
// fields. The least level hides the records below it, Info until another is chosen, and the log is
// read again for it. The first page follows the log as it grows; a later page holds still, with
// the count of records since and a way back to the newest. The server's log files are each to
// download: on a microscope that asks for its token, fetched with it (P2.22, ADR-0033), saying
// that it downloads, or that it failed.
import { computed, nextTick, reactive, ref, useId, useTemplateRef, watch } from 'vue'
import { messageOf, useConnectionStore, useDownloads } from '../../api'
import Button from '../../ui/Button.vue'
import Field from '../../ui/Field.vue'
import Icon from '../../ui/Icon.vue'
import Notice from '../../ui/Notice.vue'
import Select from '../../ui/Select.vue'
import { clockTime } from '../status'
import DrawnIcon from './DrawnIcon.vue'
import { LOG_ICONS } from './icons'
import {
  FIRST_LEVEL,
  LEVELS,
  LEVEL_WORDS,
  PER_PAGE,
  groupEntries,
  highest,
  isLevel,
  recordTime,
  sizeOf,
  type Entry,
  type LogFile,
  type LogGroup,
} from './log'
import LogLevel from './LogLevel.vue'
import { useLogReader } from './reader'

const connection = useConnectionStore()
const titleId = useId()

/** The least level chosen, as the select holds it. */
const chosen = ref<string>(FIRST_LEVEL)
const level = computed(() => (isLevel(chosen.value) ? chosen.value : FIRST_LEVEL))
const LEVEL_OPTIONS = LEVELS.map((one) => ({ value: one, label: LEVEL_WORDS[one] }))

const log = useLogReader(level)

/** The groups open, by key. */
const open = reactive(new Set<string>())

const page = ref(1)
/** The newest record shown while a later page holds still; undefined on the first. */
const heldAt = ref<number>()
watch(page, (now) => {
  if (now === 1) heldAt.value = undefined
  else heldAt.value ??= log.book.last
})

/** The records shown, and how many are newer while the page holds. */
const shown = computed(() => {
  void log.version.value
  const all = log.book.entries
  const at = heldAt.value
  if (at === undefined) return { entries: all, newer: 0 }
  let end = all.length
  while (end > 0 && (all[end - 1]?.seq ?? 0) > at) end -= 1
  return { entries: all.slice(0, end), newer: all.length - end }
})
const groups = computed(() => groupEntries(shown.value.entries).reverse())
const pages = computed(() => Math.max(1, Math.ceil(groups.value.length / PER_PAGE)))

const top = useTemplateRef<HTMLElement>('top')
const list = useTemplateRef<HTMLElement>('list')
/**
 * Goes to page `to`, as the reader asks: its top shown, and the focus on its first group, so that
 * the page is read from its start, and the focus isn't lost with a button that turns off.
 */
async function goTo(to: number) {
  page.value = to
  await nextTick()
  top.value?.scrollIntoView?.({ block: 'start' })
  list.value?.querySelector('summary')?.focus({ preventScroll: true })
}
const onPage = computed(() =>
  groups.value.slice((page.value - 1) * PER_PAGE, page.value * PER_PAGE),
)

// Another level, the first page; fewer pages, the last there is.
watch(level, () => {
  page.value = 1
  open.clear()
})
watch(pages, (count) => (page.value = Math.min(page.value, count)))

// Older records read while the last page has room, or no next page shows yet.
watch(
  () =>
    [
      groups.value.length,
      page.value,
      log.older.value,
      log.reading.value,
      log.readingOlder.value,
      log.olderUnread.value,
    ] as const,
  ([count, now, older, reading, readingOlder, failed]) => {
    if (older && !reading && !readingOlder && failed === undefined && count <= now * PER_PAGE) {
      void log.readOlder()
    }
  },
  { immediate: true },
)

function toggled(group: LogGroup, event: Event): void {
  if ((event.target as HTMLDetailsElement).open) open.add(group.key)
  else open.delete(group.key)
}
function setAll(opened: boolean): void {
  for (const group of onPage.value) {
    if (opened) open.add(group.key)
    else open.delete(group.key)
  }
}

/** Why there is nothing to list, if there isn't. */
const nothing = computed(() => {
  if (groups.value.length > 0 || log.reading.value) return undefined
  if (log.empty.value === true) return 'The log is empty.'
  if (log.empty.value === false) {
    return `Nothing at ${LEVEL_WORDS[level.value]} or above. Choose a lower level to see more.`
  }
  return undefined
})

const showing = computed(() => {
  const count = shown.value.entries.length
  if (count === 0) return ''
  const records = count === 1 ? '1 record' : `${count.toLocaleString()} records`
  return `${records} at ${LEVEL_WORDS[level.value]} or above`
})

const newerSaid = computed(() => {
  const n = shown.value.newer
  if (n === 0) return 'Held at this page: nothing newer yet.'
  return n === 1 ? 'Held at this page: 1 newer record.' : `Held at this page: ${n} newer records.`
})

/** Older records the tab can't keep, so a page past them isn't read. */
const notKept = computed(() => {
  void log.version.value
  const last = page.value === pages.value
  return last && (log.book.trimmed || (log.older.value && log.book.full))
})

const count = (group: LogGroup) =>
  group.entries.length === 1 ? '1 record' : `${group.entries.length} records`
const began = (group: LogGroup) => clockTime(group.entries[0]?.time ?? '')
const fieldsOf = (entry: Entry) => Object.entries(entry.fields ?? {})

/** A file's link, from the API's origin, and what it is. */
const hrefOf = (file: LogFile) => new URL(file.href, connection.client.root).href
const files = useDownloads(connection.client)
const fileLabel = (file: LogFile) =>
  file.run === 'this' ? 'This run’s log' : 'The run before’s log'
const fileSaid = (file: LogFile) => {
  const size = sizeOf(file.bytes)
  return file.modified == null ? size : `${size}, changed ${clockTime(file.modified)}`
}
</script>

<template>
  <section ref="top" class="logging" :aria-labelledby="titleId">
    <header class="bar">
      <h1 :id="titleId" class="title">Logging</h1>
      <p class="showing">{{ showing }}</p>
      <span class="grow" />
      <Field label="Least level" class="level">
        <Select v-model="chosen" :options="LEVEL_OPTIONS" />
      </Field>
      <Button
        label="Expand all"
        kind="bare"
        :disabled="onPage.length === 0"
        @click="setAll(true)"
      />
      <Button
        label="Collapse all"
        kind="bare"
        :disabled="onPage.length === 0"
        @click="setAll(false)"
      />
    </header>
    <div class="body" :aria-busy="log.reading.value ? 'true' : 'false'">
      <section
        v-if="(log.files.value ?? []).length > 0"
        class="files"
        :aria-labelledby="`${titleId}-files`"
      >
        <h2 :id="`${titleId}-files`" class="heading">Log files</h2>
        <ul class="file-list">
          <li v-for="file in log.files.value" :key="file.name" :data-run="file.run">
            <a
              class="button outlined"
              :href="hrefOf(file)"
              :download="file.name"
              @click="files.save($event, hrefOf(file), file.name)"
            >
              <DrawnIcon :drawing="LOG_ICONS.download" />{{ fileLabel(file) }}
            </a>
            <span class="file-said">{{ fileSaid(file) }}</span>
          </li>
        </ul>
        <p v-if="files.saving.value" class="saving" role="status">Downloading…</p>
        <p v-else-if="files.failure.value !== undefined" class="failed" role="alert">
          The log file couldn’t be downloaded: {{ messageOf(files.failure.value) }}
        </p>
      </section>
      <p v-else-if="log.files.value !== undefined" class="empty" data-no-files>
        The server keeps no log file: it logs to this list alone.
      </p>
      <Notice
        v-if="connection.state === 'connected' && !log.offered.value"
        tone="warning"
        title="The service has no log"
      >
        Its records can’t be read until it has.
      </Notice>
      <Notice
        v-else-if="log.unread.value !== undefined"
        tone="danger"
        title="The log couldn’t be read"
      >
        <p>{{ log.unread.value }}</p>
        <Button label="Try again" @click="log.again()" />
      </Notice>
      <p v-else-if="log.reading.value && groups.length === 0" class="empty">Reading the log…</p>
      <p v-else-if="nothing !== undefined" class="empty" data-nothing>{{ nothing }}</p>
      <div v-if="heldAt !== undefined" class="held" data-held>
        <p role="status">{{ newerSaid }}</p>
        <Button label="Show the newest" kind="primary" @click="goTo(1)" />
      </div>
      <ol v-if="onPage.length > 0" ref="list" class="groups" aria-label="Groups of records">
        <li v-for="group in onPage" :key="group.key">
          <details
            class="group"
            :open="open.has(group.key)"
            :data-key="group.key"
            @toggle="toggled(group, $event)"
          >
            <summary class="summary">
              <LogLevel :level="highest(group)" />
              <span class="group-title">{{ group.title }}</span>
              <span class="meta">{{ began(group) }} · {{ count(group) }}</span>
              <Icon class="chevron" name="chevron-down" />
            </summary>
            <ol class="records">
              <li
                v-for="entry in group.entries"
                :key="entry.seq"
                class="record"
                :data-seq="entry.seq"
                :data-level="entry.level"
              >
                <time :datetime="entry.time">{{ recordTime(entry.time) }}</time>
                <LogLevel :level="entry.level" />
                <div class="said">
                  <p class="message">{{ entry.message }}</p>
                  <p v-if="group.invocation !== undefined" class="target">{{ entry.target }}</p>
                  <dl v-if="fieldsOf(entry).length > 0" class="fields">
                    <div v-for="[name, value] in fieldsOf(entry)" :key="name">
                      <dt>{{ name }}</dt>
                      <dd>{{ value }}</dd>
                    </div>
                  </dl>
                </div>
              </li>
            </ol>
          </details>
        </li>
      </ol>
      <p v-if="log.readingOlder.value" class="empty">Reading older records…</p>
      <Notice
        v-else-if="log.olderUnread.value !== undefined"
        tone="danger"
        title="Older records couldn’t be read"
      >
        <p>{{ log.olderUnread.value }}</p>
        <Button label="Try again" @click="log.readOlder()" />
      </Notice>
      <p v-else-if="notKept" class="empty" data-not-kept>
        The tab keeps the newest {{ log.book.most.toLocaleString() }} records: the log file has
        those before them.
      </p>
      <nav v-if="pages > 1" class="pages" aria-label="Pages">
        <Button label="Newer" icon="left" :disabled="page <= 1" @click="goTo(page - 1)" />
        <p class="page" aria-live="polite">Page {{ page }} of {{ pages }}</p>
        <Button label="Older" icon="right" :disabled="page >= pages" @click="goTo(page + 1)" />
      </nav>
    </div>
  </section>
</template>

<style scoped src="../../ui/button.css"></style>
<style scoped>
.logging {
  display: grid;
  grid-template-rows: auto minmax(0, 1fr);
  block-size: 100%;
}

.bar {
  display: flex;
  flex-wrap: wrap;
  align-items: flex-end;
  gap: var(--space-2) var(--space-3);
  padding: var(--space-3) var(--space-4);
  border-block-end: var(--hairline) solid var(--line-hairline);
  background: var(--surface-raised);
}

.title {
  margin: 0;
  font-size: var(--font-size-page);
  font-weight: var(--weight-semibold);
  align-self: center;
}

.showing {
  margin: 0;
  align-self: center;
  color: var(--text-muted);
}

.grow {
  flex: 1;
}

.level {
  inline-size: 10rem;
}

.body {
  display: flex;
  flex-direction: column;
  gap: var(--space-3);
  min-block-size: 0;
  overflow: auto;
  padding: var(--space-4);
}

.heading {
  margin: 0;
  font-size: var(--font-size-body);
  font-weight: var(--weight-semibold);
}

.files {
  display: grid;
  gap: var(--space-2);
}

.file-list {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-2) var(--space-4);
  margin: 0;
  padding: 0;
  list-style: none;
}

/* A link drawn as a button, as the Gallery's downloads are. */
a.button {
  text-decoration: none;
}

.file-list li {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-2);
}

.file-said,
.empty,
.meta,
.record time,
.target {
  color: var(--text-muted);
}

.empty {
  margin: 0;
}

/* A log file fetched with the token: under way, or failed. */
.saving,
.failed {
  margin: 0;
}

.saving {
  color: var(--text-muted);
}

.failed {
  color: var(--danger);
}

.held {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-3);
  padding: var(--space-2) var(--space-3);
  border: var(--hairline) solid var(--line-hairline);
  border-radius: var(--radius-raised);
  background: var(--surface-raised);
}

.held p {
  margin: 0;
}

.groups {
  display: grid;
  gap: var(--space-2);
  margin: 0;
  padding: 0;
  list-style: none;
}

.group {
  border: var(--hairline) solid var(--line-hairline);
  border-radius: var(--radius-raised);
  background: var(--surface-raised);
}

.summary {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-1) var(--space-3);
  min-block-size: var(--control);
  padding: var(--space-1) var(--space-3);
  border-radius: var(--radius-raised);
  cursor: pointer;
  list-style: none;
}

.summary::-webkit-details-marker {
  display: none;
}

.summary:hover {
  background: var(--surface-hover);
}

.summary .log-level {
  inline-size: 6.5rem;
}

.group-title {
  flex: 1;
  min-inline-size: 10rem;
  overflow-wrap: anywhere;
  font-weight: var(--weight-semibold);
}

.meta {
  font-size: var(--font-size-small);
}

.chevron {
  transition: transform var(--motion-short) var(--motion-curve);
}

.group[open] .chevron {
  transform: rotate(180deg);
}

.records {
  display: grid;
  gap: var(--space-2);
  margin: 0;
  padding: var(--space-2) var(--space-3) var(--space-3);
  border-block-start: var(--hairline) solid var(--line-hairline);
  list-style: none;
}

.record {
  display: grid;
  grid-template-columns: 6.5rem 6.5rem minmax(0, 1fr);
  gap: var(--space-3);
  align-items: baseline;
}

.record time {
  font-size: var(--font-size-small);
  font-variant-numeric: tabular-nums;
}

.said {
  display: grid;
  gap: var(--space-1);
  min-inline-size: 0;
}

.message,
.target {
  margin: 0;
  overflow-wrap: anywhere;
}

.target {
  font-size: var(--font-size-small);
}

.fields {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-1) var(--space-3);
  margin: 0;
  font-size: var(--font-size-small);
}

.fields div {
  display: flex;
  gap: var(--space-1);
  min-inline-size: 0;
}

.fields dt {
  color: var(--text-muted);
}

.fields dt::after {
  content: ':';
}

.fields dd {
  margin: 0;
  overflow-wrap: anywhere;
}

.pages {
  display: flex;
  align-items: center;
  justify-content: center;
  gap: var(--space-3);
  margin-block-start: auto;
}

.page {
  margin: 0;
  color: var(--text-muted);
}
</style>
