<script setup lang="ts">
// The Slide Scan tab's form (P4.07), after microscope's SlideScanPage.vue: the scan workflow
// chosen among the service's, by its name, with its blurb under it; then its own settings as its
// Thing serves their panel (P1.09, ADR-0011), each kept as it changes (ADR-0014), stitching
// automatically among them where the workflow has it. The panel's own button, which would run the
// workflow as P1.12 runs any action, is left out: the tab's Start runs it, and follows it. Beside
// Start, why the last didn't start. While the workflows or the panel are read it says so, and
// either that couldn't be read can be read again.
import { computed, watch } from 'vue'
import { useConnectionStore, useThingsStore } from '../../api'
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
import Field from '../../ui/Field.vue'
import Notice from '../../ui/Notice.vue'
import Select from '../../ui/Select.vue'
import type { Said } from './run'
import type { ScanWorkflow } from './scan'

const props = defineProps<{
  /** The scan workflows offered, by name. */
  scans: readonly ScanWorkflow[]
  /** The ID of the one chosen, if any is offered. */
  chosen?: string | undefined
  /** Whether the workflows have been listed. */
  listed: boolean
  /** Why the workflows couldn't be listed, if they couldn't. */
  unlisted?: string | undefined
  /** Start was pressed, and the run hasn't begun yet. */
  starting: boolean
  /** What is said beside Start: why the last run didn't start, or didn't get far. */
  said?: Said | undefined
}>()
const emit = defineEmits<{
  choose: [id: string]
  start: []
  dismiss: []
  relist: []
}>()

/** What Start says, unless the panel's button says otherwise. */
const START = 'Start the scan'

const connection = useConnectionStore()
const things = useThingsStore()
const live = computed(() => (props.chosen === undefined ? undefined : things.thing(props.chosen)))
const state = computed(() => live.value?.properties[SETTINGS_UI])
const served = computed(() =>
  state.value?.known === true ? readPanel(state.value.value) : undefined,
)
const workflow = computed(() => props.scans.find((scan) => scan.id === props.chosen))
const options = computed(() => props.scans.map((scan) => ({ value: scan.id, label: scan.name })))

/** Whether `element` is the button that runs the workflow chosen. */
function runs(element: Element): element is ButtonElement {
  const button = element as ButtonElement
  const own = props.chosen
  return (
    own !== undefined &&
    element.kind === 'button' &&
    button.action === 'run' &&
    thingOf(button.thing, own) === own
  )
}

/** `elements` without the button that runs the workflow, in their groups too. */
function withoutRun(elements: readonly Element[]): Element[] {
  return elements.flatMap((element): Element[] => {
    if (runs(element)) return []
    if (element.kind !== 'group') return [element]
    const group = element as GroupElement
    return [{ ...group, elements: withoutRun(group.elements) }]
  })
}

/** The button that runs the workflow, wherever the panel puts it. */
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
watch(
  () => (props.chosen === undefined ? undefined : connection.descriptions?.[props.chosen]),
  read,
  { immediate: true },
)

/** What the form shows: the workflows' state, then the chosen one's settings'. */
const shown = computed(() => {
  if (props.unlisted !== undefined && props.scans.length === 0) return 'unlisted'
  if (!props.listed) return 'listing'
  if (props.scans.length === 0) return 'none'
  if (live.value === undefined) return 'missing'
  if (live.value.readable(SETTINGS_UI) !== true) return 'plain'
  if (state.value?.known !== true) return state.value?.unread === undefined ? 'reading' : 'unread'
  return panel.value === undefined ? 'undrawable' : 'panel'
})
/** Whether a run can be started: a workflow is chosen, and the service serves it. */
const startable = computed(() => !['unlisted', 'listing', 'none', 'missing'].includes(shown.value))
</script>

<template>
  <div class="scan-form">
    <p v-if="shown === 'listing'" class="said" role="status">Reading the scans it takes…</p>
    <Notice v-else-if="shown === 'unlisted'" tone="danger" title="Couldn’t read its scans">
      <p>{{ unlisted }}</p>
      <Button class="again" label="Try again" @click="emit('relist')" />
    </Notice>
    <Notice v-else-if="shown === 'none'" tone="warning" title="This microscope takes no scans">
      The service offers no scan workflow.
    </Notice>
    <template v-else>
      <Field label="Scan workflow" :hint="workflow?.blurb">
        <Select
          :model-value="chosen ?? ''"
          :options="options"
          :disabled="starting"
          @update:model-value="emit('choose', $event)"
        />
      </Field>
      <PanelView
        v-if="shown === 'panel' && panel !== undefined && chosen !== undefined"
        :key="chosen"
        :panel="panel"
        :own="chosen"
        :level="3"
        @refresh="read"
      />
      <p v-else-if="shown === 'reading'" class="said" role="status">Reading its settings…</p>
      <p v-else-if="shown === 'plain'" class="said">It has no settings to set.</p>
      <Notice v-else-if="shown === 'unread'" tone="danger" title="Couldn’t read its settings">
        <p>{{ state?.unread }}</p>
        <Button class="again" label="Try again" @click="read" />
      </Notice>
      <Notice v-else-if="shown === 'undrawable'" tone="danger" title="Its settings can’t be shown">
        What the service serves isn’t a panel this app can read.
      </Notice>
    </template>
    <div v-if="startable" class="start">
      <Button
        kind="primary"
        :label="starting ? 'Starting…' : label"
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
.scan-form {
  display: flex;
  flex-direction: column;
  gap: var(--space-3);
}

.said {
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
