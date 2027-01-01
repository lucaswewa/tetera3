<script setup lang="ts">
// The Sequence tab (P4.08), after microscope's SequencePage.vue: OpenFlexure's timelapse, set up,
// run, watched and found in the Gallery. Its pane shows, in turn, the form, the run as it goes,
// and how it ended; beside it, the sequence's newest frame once it has one, else the live image.
// A run started in another tab or through the API is picked up (`run.ts`). As one part takes
// another's place, the focus that went with the part before goes to the new one's heading, and a
// run's end is said to screen readers wherever the focus is.
import { computed, nextTick, ref, watch } from 'vue'
import { LiveImage } from '../live-image'
import LatestFrame from './LatestFrame.vue'
import { useSequenceRun } from './run'
import SequenceEnd from './SequenceEnd.vue'
import SequenceForm from './SequenceForm.vue'
import SequenceProgress from './SequenceProgress.vue'

const run = useSequenceRun()
const {
  shown,
  record,
  told,
  details,
  latest,
  standing,
  ran,
  end,
  said,
  uncancelled,
  cancelling,
  dataset,
} = run

const pane = ref<HTMLElement>()
const part = computed(() => (shown.value === 'starting' ? 'form' : shown.value))
const log = computed(() => record.value?.log ?? [])
const name = computed(() => details.value?.entry.card.name)

// The part before went, and the focus with it: the new part's heading takes it.
watch(part, async () => {
  await nextTick()
  const active = document.activeElement
  if (active === null || active === document.body) {
    pane.value?.querySelector<HTMLElement>('h2')?.focus()
  }
})

/** A run's end, as a screen reader is told it. */
const announced = computed(() =>
  end.value === undefined ? '' : `${end.value.title}. ${end.value.text}`,
)
</script>

<template>
  <section class="sequence-tab" aria-labelledby="sequence-tab-title">
    <h1 id="sequence-tab-title" class="visually-hidden">Sequence</h1>
    <div ref="pane" class="pane">
      <section v-if="part === 'form'" class="part" aria-labelledby="sequence-new">
        <h2 id="sequence-new" tabindex="-1">New sequence</h2>
        <SequenceForm
          :starting="shown === 'starting'"
          :said="said"
          @start="run.start"
          @dismiss="run.dismiss"
        />
      </section>
      <section v-else-if="part === 'running'" class="part" aria-labelledby="sequence-running">
        <h2 id="sequence-running" tabindex="-1">Running</h2>
        <SequenceProgress
          :name="name"
          :told="told"
          :standing="standing"
          :log="log"
          :cancelling="cancelling"
          :uncancelled="uncancelled"
          @cancel="run.cancel"
        />
      </section>
      <section v-else-if="end !== undefined" class="part" aria-labelledby="sequence-ended">
        <h2 id="sequence-ended" tabindex="-1">Sequence ended</h2>
        <SequenceEnd
          :end="end"
          :dataset="dataset"
          :details="details"
          :standing="standing"
          :ran="ran"
          :log="log"
          @again="run.again"
        />
      </section>
    </div>
    <div class="image">
      <LatestFrame v-if="latest !== undefined" :frame="latest" :name="name" />
      <LiveImage v-else />
    </div>
    <p class="visually-hidden" role="status">{{ announced }}</p>
  </section>
</template>

<style scoped>
.sequence-tab {
  display: flex;
  block-size: 100%;
  overflow: hidden;
}

.pane {
  display: flex;
  flex: none;
  flex-direction: column;
  gap: var(--space-6);
  inline-size: 24rem;
  max-inline-size: 45%;
  padding: var(--space-4);
  overflow-y: auto;
  border-inline-end: var(--hairline) solid var(--line-hairline);
  background: var(--surface-pane);
}

.part {
  display: flex;
  flex-direction: column;
  gap: var(--space-3);
}

h2 {
  margin: 0;
}

.image {
  position: relative;
  flex: 1;
  min-inline-size: 0;
}
</style>
