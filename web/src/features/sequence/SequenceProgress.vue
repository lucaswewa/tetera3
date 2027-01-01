<script setup lang="ts">
// A sequence as it runs (P4.08), after microscope's SequencePage.vue: its name, once its dataset
// is made; the points taken of its points, and those skipped; the time it has run and the time
// until its last point, from the service's times; what it does now, with its autofocus's words
// while it focuses; how far it has got; its log as it comes; and Cancel, which keeps the focus as
// it says it is cancelling.
import { computed } from 'vue'
import Button from '../../ui/Button.vue'
import Notice from '../../ui/Notice.vue'
import SequenceLog from './SequenceLog.vue'
import { clock, type LogLine, type Standing, type Told } from './sequence'

const props = defineProps<{
  /** The sequence's name, once its dataset is made. */
  name?: string | undefined
  told: Told
  standing: Standing
  log: readonly LogLine[]
  /** Cancel was pressed, and the run hasn't ended yet. */
  cancelling: boolean
  /** Why Cancel didn't, if it didn't. */
  uncancelled?: string | undefined
}>()
const emit = defineEmits<{ cancel: [] }>()

const DASH = '–'

const taken = computed(() => {
  const { taken, points } = props.standing
  if (taken === undefined) return DASH
  return points === undefined ? String(taken) : `${taken} of ${points}`
})
const skipped = computed(() => String(props.standing.skipped ?? DASH))
const ran = computed(() => (props.standing.ran === undefined ? DASH : clock(props.standing.ran)))
const left = computed(() => (props.standing.left === undefined ? DASH : clock(props.standing.left)))

/** What it does now, in its words. */
const doing = computed(() => {
  const { progress, focusing, started } = props.told
  if (progress === undefined) {
    return started ? 'Starting…' : 'Waiting its turn for the instrument…'
  }
  return focusing === undefined ? progress.message : `${progress.message}: ${focusing}`
})
</script>

<template>
  <div class="sequence-progress">
    <dl class="facts">
      <div v-if="name !== undefined">
        <dt>Sequence</dt>
        <dd data-fact="name">{{ name }}</dd>
      </div>
      <div>
        <dt>Points taken</dt>
        <dd data-fact="taken">{{ taken }}</dd>
      </div>
      <div>
        <dt>Points skipped</dt>
        <dd data-fact="skipped">{{ skipped }}</dd>
      </div>
      <div>
        <dt>Time run</dt>
        <dd data-fact="ran">{{ ran }}</dd>
      </div>
      <div>
        <dt>Time left</dt>
        <dd data-fact="left">{{ left }}</dd>
      </div>
    </dl>
    <progress
      class="how-far"
      aria-label="How far the sequence has got"
      :value="told.progress?.fraction"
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
    <SequenceLog :log="log" label="The sequence’s log" />
  </div>
</template>

<style scoped>
.sequence-progress {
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
