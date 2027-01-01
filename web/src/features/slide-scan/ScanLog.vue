<script setup lang="ts">
// A scan's log as it comes (P4.07), after microscope's SlideScanPage.vue, as P4.08's Sequence tab
// shows its own: its run's lines, each at its time by the reader's clock, the newest last, the box
// following them unless the reader has scrolled up to read; the workflow's own, its stacks' and
// its stitch's without the names the server's log gives them; a long scan's earliest lines left
// out, saying how many. It is no live region: the part says what the scan does now, once, as it
// changes.
import { computed, nextTick, ref, watch } from 'vue'
import { LOG_SHOWN, counted, lineOf, linesOf, type LogLine } from './scan'

const props = defineProps<{
  log: readonly LogLine[]
  /** Its name, as a screen reader says it. */
  label: string
}>()

// Null once the box is gone: a scroll on its way may still come as it goes.
const box = ref<HTMLElement | null>(null)
const shown = computed(() => linesOf(props.log, LOG_SHOWN))
const time = new Intl.DateTimeFormat(undefined, { timeStyle: 'medium' })

/** `created`, a line's time, as the reader's clock says it; as given if it isn't a time. */
function timeOf(created: string): string {
  const at = new Date(created)
  return Number.isNaN(at.getTime()) ? created : time.format(at)
}

/** Whether the reader is at its end: the box follows new lines only then. */
let atEnd = true
function scrolled(): void {
  const element = box.value
  if (element !== null) {
    atEnd = element.scrollHeight - element.scrollTop - element.clientHeight < 8
  }
}

watch(
  () => props.log.length,
  async () => {
    if (!atEnd) return
    await nextTick()
    const element = box.value
    if (element !== null) element.scrollTop = element.scrollHeight
  },
  { immediate: true },
)
</script>

<template>
  <!-- It scrolls, so it takes the focus: its lines can be read by keyboard. -->
  <div
    ref="box"
    class="log"
    role="log"
    aria-live="off"
    :aria-label="label"
    tabindex="0"
    @scroll="scrolled"
  >
    <p v-if="shown.before > 0" class="before">
      {{ counted(shown.before, 'earlier line') }} left out.
    </p>
    <ol v-if="shown.lines.length > 0">
      <li v-for="(line, n) in shown.lines" :key="shown.before + n">
        <time :datetime="line.created">{{ timeOf(line.created) }}</time>
        <span class="message">{{ lineOf(line.message) }}</span>
      </li>
    </ol>
    <p v-else class="before">Nothing yet.</p>
  </div>
</template>

<style scoped>
.log {
  max-block-size: 16rem;
  overflow-y: auto;
  padding: var(--space-2) var(--space-3);
  border: var(--hairline) solid var(--line-hairline);
  border-radius: var(--radius-control);
  background: var(--surface-field);
  font-size: var(--font-size-small);
}

ol {
  display: grid;
  gap: var(--space-1);
  margin: 0;
  padding: 0;
  list-style: none;
}

li {
  display: flex;
  gap: var(--space-2);
}

time {
  flex: none;
  color: var(--text-muted);
  font-variant-numeric: tabular-nums;
}

.message {
  min-inline-size: 0;
  overflow-wrap: anywhere;
}

.before {
  margin: 0 0 var(--space-1);
  color: var(--text-muted);
}
</style>
