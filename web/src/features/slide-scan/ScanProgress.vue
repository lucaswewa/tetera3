<script setup lang="ts">
// A scan as it runs (P4.07), after microscope's SlideScanPage.vue and ScanInfo.vue: its workflow,
// and its dataset's name once it is made; the images taken, of how many where the plan knows; the
// time it has run, from the service's times; what it does now, with what a smart stack says
// within a site; how far it has got; its log as it comes; and Cancel, which keeps the focus as it
// says it is cancelling, until the scan has stopped.
import { computed } from 'vue'
import Button from '../../ui/Button.vue'
import Notice from '../../ui/Notice.vue'
import { clock, type Images, type LogLine, type Told } from './scan'
import ScanLog from './ScanLog.vue'

const props = defineProps<{
  /** The workflow's name. */
  workflow?: string | undefined
  /** The scan's name, once its dataset is made. */
  name?: string | undefined
  told: Told
  images: Images
  /** How long it has run, s, once its job has started. */
  elapsed?: number | undefined
  log: readonly LogLine[]
  /** Cancel was pressed, and the run hasn't ended yet. */
  cancelling: boolean
  /** Why Cancel didn't, if it didn't. */
  uncancelled?: string | undefined
}>()
const emit = defineEmits<{ cancel: [] }>()

const DASH = '–'

const taken = computed(() => {
  const { taken, planned } = props.images
  if (taken === undefined) return DASH
  return planned === undefined ? String(taken) : `${taken} of ${planned}`
})
const ran = computed(() => (props.elapsed === undefined ? DASH : clock(props.elapsed)))

/** What it does now, in its words. */
const doing = computed(() => {
  if (props.cancelling) return 'Cancelling: the scan keeps what it took, and the stage goes back…'
  const { doing, started } = props.told
  if (doing !== undefined && doing !== '') return doing
  return started ? 'Starting…' : 'Waiting its turn for the instrument…'
})
</script>

<template>
  <div class="scan-progress">
    <dl class="facts">
      <div v-if="workflow !== undefined">
        <dt>Workflow</dt>
        <dd data-fact="workflow">{{ workflow }}</dd>
      </div>
      <div v-if="name !== undefined">
        <dt>Scan</dt>
        <dd data-fact="name">{{ name }}</dd>
      </div>
      <div>
        <dt>Images taken</dt>
        <dd data-fact="taken">{{ taken }}</dd>
      </div>
      <div>
        <dt>Time run</dt>
        <dd data-fact="ran">{{ ran }}</dd>
      </div>
    </dl>
    <progress
      class="how-far"
      aria-label="How far the scan has got"
      :value="told.latest?.fraction"
      max="1"
    />
    <p class="doing" role="status">{{ doing }}</p>
    <div class="row">
      <Button
        kind="danger"
        :label="cancelling ? 'Cancelling…' : 'Cancel'"
        :aria-disabled="cancelling ? 'true' : undefined"
        @click="emit('cancel')"
      />
    </div>
    <Notice v-if="uncancelled !== undefined" tone="danger" title="It didn’t cancel" live>
      {{ uncancelled }}
    </Notice>
    <h3>Its log</h3>
    <ScanLog :log="log" label="The scan’s log" />
  </div>
</template>

<style scoped>
.scan-progress {
  display: flex;
  flex-direction: column;
  gap: var(--space-3);
}

.facts {
  display: grid;
  grid-template-columns: max-content 1fr;
  gap: var(--space-1) var(--space-3);
  margin: 0;
}

.facts > div {
  display: contents;
}

dt {
  color: var(--text-muted);
}

dd {
  margin: 0;
  font-variant-numeric: tabular-nums;
  overflow-wrap: anywhere;
}

.how-far {
  inline-size: 100%;
  accent-color: var(--accent-fill);
}

.doing {
  margin: 0;
  color: var(--accent-text);
  overflow-wrap: anywhere;
}

h3 {
  margin: 0;
  font-size: var(--font-size-body);
}

/* Cancelling: as a button that is disabled looks, though it keeps the focus. */
.row .button[aria-disabled='true'],
.row .button[aria-disabled='true']:hover,
.row .button[aria-disabled='true']:active {
  border-color: var(--line-hairline);
  background: var(--surface-pane);
  color: var(--text-muted);
  cursor: progress;
}
</style>
