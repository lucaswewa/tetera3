<script setup lang="ts">
// The status indicator (P1.21), at the rail's foot, where P1.11's shell draws it: a component with
// no props, exported by default, which the shell finds by its path. After Tetera's
// `web/src/features/status/StatusIndicator.vue`: the microscope's level as an icon over its word,
// never its colour alone, a button that opens the status's details in a dialog. A change from one
// level known to another is said once to a screen reader, politely: the connection's own banner
// says when the microscope doesn't answer.
import { computed, ref, watch } from 'vue'
import Button from '../../ui/Button.vue'
import Dialog from '../../ui/Dialog.vue'
import LevelIcon from './LevelIcon.vue'
import { LOOKS, said, type Level } from './levels'
import StatusDetails from './StatusDetails.vue'
import { useInstrumentStatus } from './status'

defineOptions({ name: 'StatusIndicator' })

const store = useInstrumentStatus()
const open = ref(false)
const word = computed(() => LOOKS[store.level].word)

/** What the last change of level said, for a screen reader. */
const news = ref('')
/** The last level known, through any time without one. */
let before: Level | undefined
watch(
  () => store.level,
  (level) => {
    const status = store.status
    if (level === 'unknown' || status === undefined) return
    news.value = said(before, status) ?? news.value
    before = level
  },
  { immediate: true },
)
</script>

<template>
  <div class="status-indicator">
    <button
      type="button"
      class="indicator"
      :data-level="store.level"
      aria-haspopup="dialog"
      :aria-expanded="open"
      @click="open = true"
    >
      <LevelIcon :level="store.level" large />
      <span class="word"><span class="visually-hidden">Status: </span>{{ word }}</span>
    </button>
    <span class="visually-hidden" aria-live="polite" aria-atomic="true" data-news>{{ news }}</span>
    <Dialog
      v-model:open="open"
      title="The microscope’s status"
      description="How the microscope is, and why, as its service says."
    >
      <StatusDetails />
      <template #buttons>
        <Button label="Close" kind="primary" @click="open = false" />
      </template>
    </Dialog>
  </div>
</template>

<style scoped>
.status-indicator {
  display: grid;
  inline-size: 100%;
  block-size: 100%;
}

/* As a tab of the rail: its icon over its word, the window's colours under the pointer. */
.indicator {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: calc(var(--space-1) / 2);
  margin: var(--space-1);
  padding: 0;
  border: 0;
  border-radius: var(--radius-raised);
  background: none;
  color: var(--text);
  font: inherit;
  font-size: var(--font-size-small);
  line-height: 1.25;
  cursor: pointer;
  transition: background-color var(--motion-short) var(--motion-curve);
}

.indicator:hover,
.indicator[aria-expanded='true'] {
  background: var(--surface-hover);
}

.word {
  max-inline-size: 100%;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
</style>
