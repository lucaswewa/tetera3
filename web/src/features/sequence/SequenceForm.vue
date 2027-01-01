<script setup lang="ts">
// The Sequence tab's form (P4.08), after microscope's SequencePage.vue: the `sequence` workflow's
// settings as its Thing serves their panel (P1.09, ADR-0011), each kept as it changes (ADR-0014):
// the interval; the duration, in hours, minutes and seconds; autofocus before each frame, and its
// range; and a name. The panel's own button, which would run the workflow as P1.12 runs any
// action, is left out: the tab's Start runs it, and follows it. Under the fields, how many frames
// the sequence takes as it is set; beside Start, why the last didn't start. While the panel is
// read it says so, and one that couldn't be read can be read again.
import { computed, watch } from 'vue'
import { useConnectionStore, useProperty, useThingsStore } from '../../api'
import {
  PanelView,
  SETTINGS_UI,
  readPanel,
  thingOf,
  type ButtonElement,
  type Element,
  type GroupElement,
} from '../../server-ui'
import Button from '../../ui/Button.vue'
import Notice from '../../ui/Notice.vue'
import type { Said } from './run'
import { SEQUENCE, planOf } from './sequence'

defineProps<{
  /** Start was pressed, and the run hasn't begun yet. */
  starting: boolean
  /** What is said beside Start: why the last run didn't start, or didn't get far. */
  said?: Said | undefined
}>()
const emit = defineEmits<{ start: []; dismiss: [] }>()

/** What Start says, unless the panel's button says otherwise. */
const START = 'Start the sequence'

const connection = useConnectionStore()
const things = useThingsStore()
const live = computed(() => things.thing(SEQUENCE))
const state = computed(() => live.value?.properties[SETTINGS_UI])
const served = computed(() =>
  state.value?.known === true ? readPanel(state.value.value) : undefined,
)

/** Whether `element` is the button that runs the sequence. */
function runs(element: Element): element is ButtonElement {
  const button = element as ButtonElement
  return (
    element.kind === 'button' &&
    button.action === 'run' &&
    thingOf(button.thing, SEQUENCE) === SEQUENCE
  )
}

/** `elements` without the button that runs the sequence, in their groups too. */
function withoutRun(elements: readonly Element[]): Element[] {
  return elements.flatMap((element): Element[] => {
    if (runs(element)) return []
    if (element.kind !== 'group') return [element]
    const group = element as GroupElement
    return [{ ...group, elements: withoutRun(group.elements) }]
  })
}

/** The button that runs the sequence, wherever the panel puts it. */
function runButton(elements: readonly Element[]): ButtonElement | undefined {
  for (const element of elements) {
    if (runs(element)) return element
    if (element.kind === 'group') {
      const found = runButton((element as GroupElement).elements)
      if (found !== undefined) return found
    }
  }
  return undefined
}

const panel = computed(() =>
  served.value === undefined ? undefined : { elements: withoutRun(served.value.elements) },
)
const label = computed(() => {
  const found = served.value === undefined ? undefined : runButton(served.value.elements)
  return found?.label ?? START
})

function read(): void {
  const found = live.value
  if (found?.readable(SETTINGS_UI) === true) void found.read(SETTINGS_UI)
}
watch(() => connection.descriptions?.[SEQUENCE], read, { immediate: true })

const shown = computed(() => {
  const all = connection.descriptions
  if (all === undefined) return 'reading'
  if (all[SEQUENCE] === undefined) return 'missing'
  if (live.value?.readable(SETTINGS_UI) !== true) return 'none'
  if (state.value?.known !== true) return state.value?.unread === undefined ? 'reading' : 'unread'
  return panel.value === undefined ? 'undrawable' : 'panel'
})

const interval = useProperty(SEQUENCE, 'interval_s')
const duration = useProperty(SEQUENCE, 'duration_s')
/** How many frames it takes, as it is set. */
const plan = computed(() => planOf(interval.state.value?.value, duration.state.value?.value))
</script>

<template>
  <div class="sequence-form">
    <PanelView
      v-if="shown === 'panel' && panel !== undefined"
      :panel="panel"
      :own="SEQUENCE"
      :level="3"
      @refresh="read"
    />
    <p v-else-if="shown === 'reading'" class="said" role="status">Reading its settings…</p>
    <Notice
      v-else-if="shown === 'missing'"
      tone="warning"
      title="This microscope takes no sequences"
    >
      The service doesn’t offer them.
    </Notice>
    <Notice v-else-if="shown === 'unread'" tone="danger" title="Couldn’t read its settings">
      <p>{{ state?.unread }}</p>
      <Button class="again" label="Try again" @click="read" />
    </Notice>
    <Notice v-else tone="danger" title="Its settings can’t be shown">
      What the service serves isn’t a panel this app can read.
    </Notice>
    <p v-if="plan !== undefined && shown === 'panel'" class="plan" data-plan>{{ plan }}.</p>
    <div class="start">
      <Button
        kind="primary"
        :label="starting ? 'Starting…' : label"
        :disabled="shown === 'missing'"
        :aria-disabled="starting ? 'true' : undefined"
        @click="!starting && emit('start')"
      />
    </div>
    <Notice
      v-if="said !== undefined"
      :tone="said.tone"
      :title="said.title"
      live
      dismissible
      @dismiss="emit('dismiss')"
    >
      {{ said.text }}
    </Notice>
  </div>
</template>

<style scoped>
.sequence-form {
  display: flex;
  flex-direction: column;
  gap: var(--space-3);
}

.said,
.plan {
  margin: 0;
  color: var(--text-muted);
}

.again {
  margin-block-start: var(--space-2);
}

/* Starting: as a button that is disabled looks, though it keeps the focus. */
.start .button[aria-disabled='true'],
.start .button[aria-disabled='true']:hover,
.start .button[aria-disabled='true']:active {
  border-color: var(--line-hairline);
  background: var(--surface-pane);
  color: var(--text-muted);
  cursor: progress;
}
</style>
