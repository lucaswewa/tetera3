<script setup lang="ts">
// The Slide Scan tab (P4.07), after microscope's SlideScanPage.vue: a scan chosen among the
// service's scan workflows and set up, run, watched as its mosaic grows, and found in the Gallery,
// stitched. Its pane shows, in turn, the form, the scan as it goes, and how it ended; beside it, the
// scan's live mosaic once the service has drawn one, else the live image, as for a stack, which
// has none. A scan started in another tab or through the API is picked up (`run.ts`). As one part
// takes another's place, the focus that went with the part before goes to the new one's heading,
// and a scan's end is said to screen readers wherever the focus is.
import { computed, nextTick, ref, watch } from 'vue'
import { LiveImage } from '../live-image'
import MosaicPreview from './MosaicPreview.vue'
import { useLiveMosaic } from './mosaic'
import { useScanRun } from './run'
import ScanEnd from './ScanEnd.vue'
import ScanForm from './ScanForm.vue'
import ScanProgress from './ScanProgress.vue'

const run = useScanRun()
const {
  scans,
  listed,
  unlisted,
  chosen,
  shown,
  record,
  runName,
  told,
  details,
  images,
  elapsed,
  output,
  end,
  said,
  uncancelled,
  cancelling,
  dataset,
  stitched,
} = run

/** The dataset whose mosaic shows: the scan's, unless the Gallery says it is no scan. */
const drawn = computed(() => {
  if (shown.value === 'form' || shown.value === 'starting') return undefined
  const kind = details.value?.dataset.kind
  return kind === undefined || kind === 'scan' ? dataset.value : undefined
})
const mosaic = useLiveMosaic(drawn)
const picture = computed(() => (drawn.value === undefined ? undefined : mosaic.picture.value))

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

/** A scan's end, as a screen reader is told it. */
const announced = computed(() =>
  end.value === undefined ? '' : `${end.value.title}. ${end.value.text}`,
)
</script>

<template>
  <section class="slide-scan-tab" aria-labelledby="slide-scan-tab-title">
    <h1 id="slide-scan-tab-title" class="visually-hidden">Slide Scan</h1>
    <div ref="pane" class="pane">
      <section v-if="part === 'form'" class="part" aria-labelledby="slide-scan-new">
        <h2 id="slide-scan-new" tabindex="-1">New scan</h2>
        <ScanForm
          :scans="scans"
          :chosen="chosen"
          :listed="listed"
          :unlisted="unlisted"
          :starting="shown === 'starting'"
          :said="said"
          @choose="run.choose"
          @start="run.start"
          @dismiss="run.dismiss"
          @relist="run.list"
        />
      </section>
      <section v-else-if="part === 'running'" class="part" aria-labelledby="slide-scan-running">
        <h2 id="slide-scan-running" tabindex="-1">Scanning</h2>
        <ScanProgress
          :workflow="runName"
          :name="name"
          :told="told"
          :images="images"
          :elapsed="elapsed"
          :log="log"
          :cancelling="cancelling"
          :uncancelled="uncancelled"
          @cancel="run.cancel"
        />
      </section>
      <section v-else-if="end !== undefined" class="part" aria-labelledby="slide-scan-ended">
        <h2 id="slide-scan-ended" tabindex="-1">Scan ended</h2>
        <ScanEnd
          :end="end"
          :workflow="runName"
          :dataset="dataset"
          :stitched="stitched"
          :details="details"
          :output="output"
          :images="images"
          :elapsed="elapsed"
          :log="log"
          @again="run.again"
        />
      </section>
    </div>
    <div class="image">
      <MosaicPreview
        v-if="picture !== undefined"
        :picture="picture"
        :outline="mosaic.outline.value"
        :name="name"
        :unread="mosaic.unread.value"
      />
      <LiveImage v-else />
    </div>
    <p class="visually-hidden" role="status">{{ announced }}</p>
  </section>
</template>

<style scoped>
.slide-scan-tab {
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
